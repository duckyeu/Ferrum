//! The one place that updates of Ferrum come from.
use crate::fetch::Allowed;
use crate::manifest::{FILE, Package, SIGNATURE_FILE, Version};
use url::Url;

const HOST: &str = "github.com";
const RELEASES: &str = "/duckyeu/Ferrum/releases";
/// Where GitHub keeps the files of releases.
const STORES: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];

#[derive(Clone, Debug)]
pub struct Source {
    base: Url,
    pub allowed: Allowed,
}

impl Source {
    pub fn github() -> Self {
        let [new, old] = STORES;
        Self {
            base: Url::parse(&format!("https://{HOST}{RELEASES}")).expect("a fixed address"),
            allowed: Allowed::https(&[(HOST, RELEASES), (new, ""), (old, "")]),
        }
    }

    /// Only for tests, and only on this computer. Builds for users do not contain this.
    #[cfg(debug_assertions)]
    pub fn local(base: &str) -> Option<Self> {
        let base = Url::parse(base).ok()?;
        let allowed = Allowed::local(&base)?;
        Some(Self { base, allowed })
    }

    /// GitHub, or the server of a test.
    pub fn of_build() -> Self {
        #[cfg(debug_assertions)]
        if let Ok(base) = std::env::var("FERRUM_TEST_UPDATE_URL") {
            return Self::local(&base).expect("tests only use this computer");
        }
        Self::github()
    }

    fn at(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}/{path}", self.base.path()));
        url
    }

    pub fn manifest(&self) -> Url {
        self.at(&format!("latest/download/{FILE}"))
    }

    pub fn signature(&self) -> Url {
        self.at(&format!("latest/download/{SIGNATURE_FILE}"))
    }

    /// From the release itself, because "latest" can change between two requests.
    pub fn package(&self, version: Version, package: &Package) -> Url {
        self.at(&format!("download/v{version}/{}", package.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn addresses_are_fixed_and_leave_only_to_the_store_of_github() {
        let github = Source::github();
        assert_eq!(
            github.manifest().as_str(),
            "https://github.com/duckyeu/Ferrum/releases/latest/download/ferrum-stable.json"
        );
        let manifest = crate::manifest::tests::sample("0.2.0");
        assert_eq!(
            github
                .package(Version(0, 2, 0), &manifest.packages[0])
                .as_str(),
            "https://github.com/duckyeu/Ferrum/releases/download/v0.2.0/ferrum-app-abababababababab.pkg"
        );
        for good in [
            github.manifest().as_str(),
            "https://github.com/duckyeu/Ferrum/releases/download/v0.2.0/x",
            "https://release-assets.githubusercontent.com/a/b?sig=c",
            "https://objects.githubusercontent.com/a",
        ] {
            assert!(github.allowed.has(&url(good)), "{good}");
        }
        for bad in [
            "http://github.com/duckyeu/Ferrum/releases/latest/download/x",
            "https://github.com/other/Ferrum/releases/x",
            "https://github.com/duckyeu/Ferrum/releases/../../../other/x",
            "https://github.com/duckyeu/Ferrum/releasesX/x",
            "https://github.com.evil.test/duckyeu/Ferrum/releases/x",
            "https://user@github.com/duckyeu/Ferrum/releases/x",
            "https://github.com:444/duckyeu/Ferrum/releases/x",
            "https://raw.githubusercontent.com/duckyeu/Ferrum/main/x",
            "https://objects.githubusercontent.com.evil.test/x",
            "http://objects.githubusercontent.com/x",
            "http://127.0.0.1/duckyeu/Ferrum/releases/x",
            "file:///C:/x",
        ] {
            assert!(!github.allowed.has(&url(bad)), "{bad}");
        }
        let long = format!("https://objects.githubusercontent.com/{}", "a".repeat(9000));
        assert!(!github.allowed.has(&url(&long)));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_test_server_is_always_on_this_computer() {
        assert!(Source::local("http://127.0.0.1:80/releases").is_some());
        for bad in [
            "http://127.0.0.2/releases",
            "http://localhost/releases",
            "https://127.0.0.1/releases",
            "http://example.test/releases",
        ] {
            assert!(Source::local(bad).is_none());
        }
    }
}
