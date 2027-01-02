//! Gives the launcher an icon and a manifest. The linker takes a compiled resource file,
//! whose format is simple enough to write here without a resource compiler.
use std::path::Path;

/// The mark of Ferrum on its grid of 16, as in `Icon::Mark` of the toolkit.
const MARK: [(f32, f32); 9] = [
    (3.5, 14.0),
    (3.5, 2.0),
    (13.5, 2.0),
    (11.3, 4.9),
    (6.8, 4.9),
    (6.8, 6.9),
    (11.2, 6.9),
    (9.2, 9.7),
    (6.8, 9.7),
];
const SIZES: [usize; 6] = [16, 24, 32, 48, 64, 256];
/// Blue, green, red.
const INK: [u8; 3] = [0xfa, 0xf6, 0xf4];
const GROUND: [u8; 3] = [0x2e, 0x24, 0x1e];

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="asInvoker" uiAccess="false"/>
</requestedPrivileges></security></trustInfo>
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
<supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
</application></compatibility>
</assembly>"#;

fn is_inside(x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut before = MARK[MARK.len() - 1];
    for now in MARK {
        if (now.1 > y) != (before.1 > y)
            && x < (before.0 - now.0) * (y - now.1) / (before.1 - now.1) + now.0
        {
            inside = !inside;
        }
        before = now;
    }
    inside
}

/// A rounded square that fills the grid.
fn is_ground(x: f32, y: f32) -> bool {
    let corner = |v: f32| (4.0 - v).max(v - 12.0).max(0.0);
    corner(x).hypot(corner(y)) <= 4.0
}

/// A bitmap as icons have it: header, rows from the bottom, then an unused mask.
fn bitmap(size: usize) -> Vec<u8> {
    const STEPS: usize = 4;
    let mut out = Vec::new();
    out.extend(40u32.to_le_bytes());
    out.extend((size as i32).to_le_bytes());
    out.extend((size as i32 * 2).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 24]);
    for row in (0..size).rev() {
        for column in 0..size {
            let (mut ink, mut ground) = (0, 0);
            for step in 0..STEPS * STEPS {
                let at = |pixel: usize, part: usize| {
                    (pixel as f32 + (part as f32 + 0.5) / STEPS as f32) * 16.0 / size as f32
                };
                let (x, y) = (at(column, step % STEPS), at(row, step / STEPS));
                ground += usize::from(is_ground(x, y));
                // A little smaller than the square.
                let inner = |v: f32| (v - 8.0) / 0.78 + 8.0;
                ink += usize::from(is_inside(inner(x), inner(y)));
            }
            let all = STEPS * STEPS;
            for (ink_part, ground_part) in INK.into_iter().zip(GROUND) {
                let mixed =
                    usize::from(ink_part) * ink + usize::from(ground_part) * (all - ink.min(all));
                out.push((mixed / all) as u8);
            }
            out.push((ground * 255 / all) as u8);
        }
    }
    out.extend(vec![0; size.div_ceil(32) * 4 * size]);
    out
}

/// One entry: sizes, type and name as numbers, then the data.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for id in [kind, name] {
        out.extend(0xffffu16.to_le_bytes());
        out.extend(id.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    // Flags, then the language English.
    out.extend(0x1030u16.to_le_bytes());
    out.extend(0x0409u16.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    const ICON: u16 = 3;
    const ICON_GROUP: u16 = 14;
    const MANIFEST_KIND: u16 = 24;
    let mut file = Vec::new();
    // An empty entry marks the 32-bit format.
    file.extend(0u32.to_le_bytes());
    file.extend(32u32.to_le_bytes());
    for _ in 0..2 {
        file.extend(0xffffu16.to_le_bytes());
        file.extend(0u16.to_le_bytes());
    }
    file.extend([0; 16]);
    let mut group = Vec::new();
    for number in [0, 1, SIZES.len() as u16] {
        group.extend(number.to_le_bytes());
    }
    for (i, size) in SIZES.into_iter().enumerate() {
        let name = i as u16 + 1;
        let picture = bitmap(size);
        // 256 is written as zero.
        group.extend([size as u8, size as u8, 0, 0]);
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((picture.len() as u32).to_le_bytes());
        group.extend(name.to_le_bytes());
        resource(&mut file, ICON, name, &picture);
    }
    resource(&mut file, ICON_GROUP, 1, &group);
    resource(&mut file, MANIFEST_KIND, 1, MANIFEST.as_bytes());
    let folder = std::env::var_os("OUT_DIR").expect("cargo sets this");
    let path = Path::new(&folder).join("launcher.res");
    std::fs::write(&path, file).expect("the resources cannot be written");
    println!("cargo::rustc-link-arg-bins={}", path.display());
    println!("cargo::rustc-link-arg-bins=/MANIFEST:NO");
    // Its libraries only come from Windows (LOAD_LIBRARY_SEARCH_SYSTEM32), never from the
    // folder of the download, where somebody may have put another file with such a name.
    println!("cargo::rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
