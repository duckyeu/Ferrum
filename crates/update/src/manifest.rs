//! The signed description of one release. The signature is checked over the exact bytes of
//! the file before anything reads them.
use crate::crypto::{self, PublicKey, unhex};
use crate::{CHANNEL, PLATFORM, PRODUCT, Problem};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const SCHEMA: u32 = 1;
pub const MAX_BYTES: usize = 16 * 1024;
const DAY: u64 = 24 * 3600;
/// A signature that is valid for years would defeat the purpose of an end date.
const MAX_LIFE: u64 = 400 * DAY;

/// Names of the two files that every release has.
pub const FILE: &str = "ferrum-stable.json";
pub const SIGNATURE_FILE: &str = "ferrum-stable.json.sig";

/// Three numbers below 1000, so that the build number follows from them and the two can
/// never contradict each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub u16, pub u16, pub u16);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let plain = !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'));
            plain.then(|| part.parse::<u16>().ok()).flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    /// Grows with every release.
    pub fn build(self) -> u64 {
        u64::from(self.0) * 1_000_000 + u64::from(self.1) * 1000 + u64::from(self.2)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Ferrum itself.
    App,
    /// Chromium and its files. It rarely changes.
    Engine,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Engine => "engine",
        }
    }

    /// Most bytes of a package, packed and unpacked.
    pub fn limits(self) -> (u64, u64) {
        match self {
            Self::App => (64 << 20, 128 << 20),
            Self::Engine => (600 << 20, 1200 << 20),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub kind: Kind,
    pub name: String,
    pub size: u64,
    /// Of the file as it is downloaded.
    pub sha256: String,
    /// Bytes of all files inside.
    pub unpacked: u64,
    /// SHA-256 of the list of files inside. An engine on the disk with the same list is
    /// the same engine and need not be downloaded again.
    pub index: String,
}

impl Package {
    pub fn file_name(kind: Kind, sha256: &str) -> String {
        format!(
            "ferrum-{}-{}.pkg",
            kind.name(),
            sha256.get(..16).unwrap_or_default()
        )
    }

    fn is_valid(&self) -> bool {
        let (packed, unpacked) = self.kind.limits();
        unhex::<32>(&self.sha256).is_some()
            && unhex::<32>(&self.index).is_some()
            && self.name == Self::file_name(self.kind, &self.sha256)
            && (1..=packed).contains(&self.size)
            && (1..=unpacked).contains(&self.unpacked)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub product: String,
    pub channel: String,
    pub platform: String,
    pub build: u64,
    pub version: String,
    /// Seconds since 1970.
    pub released: u64,
    pub expires: u64,
    pub packages: Vec<Package>,
}

/// What this installation already knows.
#[derive(Clone, Debug, Default)]
pub struct Standing<'a> {
    /// The version that starts next.
    pub current: Version,
    /// The highest build that was ever signed and seen here.
    pub highest: u64,
    /// Versions that did not start.
    pub failed: &'a [String],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Current,
    New(Version),
}

impl Manifest {
    /// Nothing looks at the contents unless one of the keys signed them.
    pub fn read(bytes: &[u8], signatures: &[u8], keys: &[PublicKey]) -> Result<Self, Problem> {
        if bytes.len() > MAX_BYTES || !crypto::is_signed(keys, bytes, signatures) {
            return Err(Problem::Unsigned);
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(|_| Problem::Unknown)?;
        manifest.check().ok_or(Problem::Unknown)?;
        Ok(manifest)
    }

    /// The version if everything fits this browser and to each other.
    pub fn check(&self) -> Option<Version> {
        let version = Version::parse(&self.version)?;
        let fits = self.schema == SCHEMA
            && self.product == PRODUCT
            && self.channel == CHANNEL
            && self.platform == PLATFORM
            && self.build == version.build()
            && self.build > 0
            && self.expires > self.released
            && self.expires - self.released <= MAX_LIFE
            && self.packages.iter().all(Package::is_valid)
            && self.packages.len() == 2
            && self.package(Kind::App).is_some()
            && self.package(Kind::Engine).is_some();
        fits.then_some(version)
    }

    pub fn package(&self, kind: Kind) -> Option<&Package> {
        self.packages.iter().find(|p| p.kind == kind)
    }

    pub fn judge(&self, standing: &Standing, now: u64) -> Result<Verdict, Problem> {
        let version = self.check().ok_or(Problem::Unknown)?;
        if self.build < standing.highest.max(standing.current.build()) {
            return Err(Problem::Older);
        }
        // Somebody could hide newer releases by repeating an old answer for ever.
        if now >= self.expires {
            return Err(Problem::Expired);
        }
        if version == standing.current {
            return Ok(Verdict::Current);
        }
        if standing.failed.contains(&self.version) {
            return Err(Problem::FailedBefore(self.version.clone()));
        }
        Ok(Verdict::New(version))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::crypto::signing::PrivateKey;

    pub fn sample(version: &str) -> Manifest {
        let package = |kind, sha256: String| Package {
            kind,
            name: Package::file_name(kind, &sha256),
            size: 1000,
            sha256,
            unpacked: 5000,
            index: "cd".repeat(32),
        };
        Manifest {
            schema: SCHEMA,
            product: PRODUCT.into(),
            channel: CHANNEL.into(),
            platform: PLATFORM.into(),
            build: Version::parse(version).unwrap().build(),
            version: version.into(),
            released: 1_000_000,
            expires: 1_000_000 + 90 * DAY,
            packages: vec![
                package(Kind::App, "ab".repeat(32)),
                package(Kind::Engine, "ef".repeat(32)),
            ],
        }
    }

    fn read(key: &PrivateKey, text: &[u8]) -> Result<Manifest, Problem> {
        Manifest::read(text, &key.sign(text).unwrap(), &[key.public()])
    }

    #[test]
    fn versions_have_one_spelling_and_an_order() {
        let v = |text| Version::parse(text).unwrap();
        assert_eq!(v("0.1.0").build(), 1000);
        assert_eq!(v("12.34.567").build(), 12_034_567);
        assert_eq!(v("999.999.999").to_string(), "999.999.999");
        assert!(v("0.1.10") > v("0.1.9") && v("1.0.0") > v("0.999.999"));
        assert!(v("0.1.10").build() > v("0.1.9").build());
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.3-beta",
            "01.2.3",
            "1.2.1000",
            "1..3",
            "+1.2.3",
            " 1.2.3",
            "1.2.3\n",
            "1.2.٣",
            "../1.2",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_signed_manifest_is_read_and_any_change_to_it_is_not() {
        let key = PrivateKey::generate().unwrap();
        let text = serde_json::to_vec_pretty(&sample("0.2.0")).unwrap();
        let signature = key.sign(&text).unwrap();
        let keys = [key.public()];
        let manifest = Manifest::read(&text, &signature, &keys).unwrap();
        assert_eq!(manifest, sample("0.2.0"));
        for at in (0..text.len()).step_by(7) {
            let mut changed = text.clone();
            changed[at] ^= 1;
            assert_eq!(
                Manifest::read(&changed, &signature, &keys),
                Err(Problem::Unsigned)
            );
        }
        for changed in [
            [&text[..], b" "].concat(),
            text[..text.len() - 1].to_vec(),
            vec![],
        ] {
            let read = Manifest::read(&changed, &signature, &keys);
            assert_eq!(read, Err(Problem::Unsigned));
        }
        let other = PrivateKey::generate().unwrap();
        for (signature, keys) in [
            (&other.sign(&text).unwrap()[..], &keys[..]),
            (&signature, &[other.public()]),
            (&signature, &[]),
            (b"", &keys),
        ] {
            assert_eq!(
                Manifest::read(&text, signature, keys),
                Err(Problem::Unsigned)
            );
        }
    }

    /// Even the right key cannot make Ferrum accept something it does not understand.
    #[test]
    fn a_signature_does_not_excuse_strange_contents() {
        let key = PrivateKey::generate().unwrap();
        let good = serde_json::to_string(&sample("0.2.0")).unwrap();
        assert!(read(&key, good.as_bytes()).is_ok());
        let replace = |from: &str, to: &str| {
            assert!(good.contains(from), "{from}");
            good.replacen(from, to, 1)
        };
        let long = format!("{good}{}", " ".repeat(MAX_BYTES));
        assert_eq!(read(&key, long.as_bytes()), Err(Problem::Unsigned));
        for bad in [
            replace("\"schema\":1", "\"schema\":2"),
            replace("\"Ferrum\"", "\"Other\""),
            replace("\"stable\"", "\"beta\""),
            replace("windows-x64", "windows-arm64"),
            replace("\"build\":2000", "\"build\":2001"),
            replace("\"build\":2000", "\"build\":-1"),
            replace("\"version\":\"0.2.0\"", "\"version\":\"0.2\""),
            replace("\"schema\":1", "\"schema\":1,\"extra\":true"),
            replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
            replace("\"size\":1000", "\"size\":0"),
            replace("\"size\":1000", "\"size\":99999999999"),
            replace("\"unpacked\":5000", "\"unpacked\":99999999999"),
            replace("\"unpacked\":5000", "\"unpacked\":5000,\"run\":\"x.exe\""),
            replace("ferrum-app-", "../ferrum-app-"),
            replace("\"kind\":\"app\"", "\"kind\":\"engine\""),
            replace("\"kind\":\"app\"", "\"kind\":\"driver\""),
            replace("\"released\":1000000", "\"released\":9000000000"),
            replace("\"released\":1000000", "\"released\":0")
                .replace("\"expires\":8776000", "\"expires\":99999999"),
            format!("{good}{good}"),
            format!("{good}x"),
            "null".into(),
            "[".repeat(8000),
        ] {
            assert_eq!(read(&key, bad.as_bytes()), Err(Problem::Unknown), "{bad}");
        }
        let mut three = sample("0.2.0");
        three.packages.push(three.packages[0].clone());
        let three = serde_json::to_vec(&three).unwrap();
        assert_eq!(read(&key, &three), Err(Problem::Unknown));
    }

    #[test]
    fn older_expired_and_failed_releases_are_refused() {
        let manifest = sample("0.2.0");
        let now = manifest.released + DAY;
        let failed = vec!["0.2.0".to_owned()];
        let at = |current: &str, highest: u64| Standing {
            current: Version::parse(current).unwrap(),
            highest,
            failed: &[],
        };
        let new = Ok(Verdict::New(Version(0, 2, 0)));
        assert_eq!(manifest.judge(&at("0.1.0", 0), now), new);
        // Seen before, but the download failed.
        assert_eq!(manifest.judge(&at("0.1.0", 2000), now), new);
        assert_eq!(
            manifest.judge(&at("0.2.0", 2000), now),
            Ok(Verdict::Current)
        );
        for standing in [at("0.2.1", 0), at("0.1.0", 2001), at("1.0.0", 1)] {
            assert_eq!(manifest.judge(&standing, now), Err(Problem::Older));
        }
        for current in ["0.1.0", "0.2.0"] {
            let late = manifest.judge(&at(current, 0), manifest.expires);
            assert_eq!(late, Err(Problem::Expired));
        }
        let standing = Standing {
            failed: &failed,
            ..at("0.1.0", 2000)
        };
        assert_eq!(
            manifest.judge(&standing, now),
            Err(Problem::FailedBefore("0.2.0".into()))
        );
    }
}
