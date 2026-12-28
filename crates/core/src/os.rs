//! Which operating system a server runs, for showing its logo. Read from `/etc/os-release`,
//! a few appliance markers and `uname -s`, and reduced to a slug from a fixed table, so
//! nothing the server prints is ever used as is.

use crate::session::Connection;

/// Appliances and flavors whose os-release just says Arch, Debian, Fedora, Ubuntu or FreeBSD,
/// then the distribution, then the kernel. The first `ID=` line wins.
const COMMAND: &str = "test -d /etc/pve && echo ID=proxmox; \
command -v midclt >/dev/null 2>&1 && echo ID=truenas; \
test -e /etc/unraid-version && echo ID=unraid; \
test -d /etc/openmediavault && echo ID=openmediavault; \
test -e /etc/synoinfo.conf && echo ID=synology; \
test -d /usr/local/opnsense && echo ID=opnsense; \
grep -qs pfSense /etc/platform && echo ID=pfsense; \
test -e /etc/mx-version && echo ID=mx; \
test -d ~/.local/share/omarchy && echo ID=omarchy; \
grep -qs ^TAILS_ /etc/os-release && echo ID=tails; \
grep -qs ^VARIANT_ID=coreos /etc/os-release && echo ID=fedora-coreos; \
sed -En 's/^Package: ([klx]ubuntu)-desktop$/ID=\\1/p' /var/lib/dpkg/status 2>/dev/null; \
cat /etc/os-release 2>/dev/null; uname -s";

/// The logo slug of the server behind `conn`, `None` when it can't be told (Windows, a
/// forced command, an unknown kernel).
pub async fn detect(conn: &Connection) -> Option<&'static str> {
    let out = conn.exec(COMMAND).await.ok()?;
    parse(&out.stdout_str())
}

/// Pick the slug from the output of [`COMMAND`]: the `ID`, then each `ID_LIKE` (a derivative
/// gets its parent's logo), then the kernel name.
pub fn parse(out: &str) -> Option<&'static str> {
    let mut ids = Vec::new();
    let mut like = Vec::new();
    let mut kernel = None;
    for line in out.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("ID=") {
            ids.push(unquote(v));
        } else if let Some(v) = line.strip_prefix("ID_LIKE=") {
            like.extend(unquote(v).split_whitespace());
        } else if !line.is_empty() && line.chars().all(|c| c.is_ascii_alphanumeric()) {
            kernel = Some(line);
        }
    }
    ids.into_iter()
        .chain(like)
        .chain(kernel)
        .find_map(|id| slug(&id.to_ascii_lowercase()))
}

fn unquote(v: &str) -> &str {
    v.trim_matches(|c| c == '"' || c == '\'')
}

/// A logo the app ships, one per file in its `icons/os` folder.
#[derive(Debug)]
pub struct Logo {
    pub slug: &'static str,
    /// What the host form lists it as.
    pub title: &'static str,
    /// os-release `ID`s (and lowercase `uname -s`) shown with it. Derivatives not listed
    /// reach their parent's through `ID_LIKE`.
    ids: &'static [&'static str],
}

impl Logo {
    const fn new(slug: &'static str, title: &'static str, ids: &'static [&'static str]) -> Self {
        Self { slug, title, ids }
    }

    /// Whether a search (lowercase) finds this logo by name, slug or os-release ID.
    pub fn matches(&self, query: &str) -> bool {
        self.title.to_lowercase().contains(query)
            || self.slug.contains(query)
            || self.ids.iter().any(|id| id.contains(query))
    }
}

pub const LOGOS: &[Logo] = &[
    Logo::new("almalinux", "AlmaLinux", &["almalinux"]),
    Logo::new("alpinelinux", "Alpine Linux", &["alpine"]),
    Logo::new("aosc", "AOSC OS", &["aosc"]),
    Logo::new("archcraft", "Archcraft", &["archcraft"]),
    Logo::new("archlabs", "ArchLabs", &["archlabs"]),
    Logo::new("archlinux", "Arch Linux", &["arch", "archarm"]),
    Logo::new("arcolinux", "ArcoLinux", &["arcolinux"]),
    Logo::new("artixlinux", "Artix Linux", &["artix"]),
    Logo::new("asahilinux", "Asahi Linux", &["fedora-asahi-remix"]),
    Logo::new("biglinux", "BigLinux", &["biglinux"]),
    Logo::new("cachyos", "CachyOS", &["cachyos"]),
    Logo::new("centos", "CentOS", &["centos"]),
    Logo::new("crystal", "Crystal Linux", &["crystal"]),
    Logo::new("debian", "Debian", &["debian"]),
    Logo::new("deepin", "deepin", &["deepin"]),
    Logo::new("devuan", "Devuan", &["devuan"]),
    Logo::new("elementary", "elementary OS", &["elementary"]),
    Logo::new("endeavouros", "EndeavourOS", &["endeavouros"]),
    Logo::new("fedora", "Fedora", &["fedora"]),
    Logo::new("fedoracoreos", "Fedora CoreOS", &["fedora-coreos"]),
    Logo::new("freebsd", "FreeBSD", &["freebsd"]),
    Logo::new("garudalinux", "Garuda Linux", &["garuda"]),
    Logo::new("gentoo", "Gentoo", &["gentoo"]),
    Logo::new("gnome", "GNOME OS", &["org.gnome.os"]),
    Logo::new(
        "googlecontaineroptimizedos",
        "Container-Optimized OS",
        &["cos"],
    ),
    Logo::new("guix", "GNU Guix System", &["guix"]),
    Logo::new("homeassistant", "Home Assistant OS", &["haos"]),
    Logo::new("hyperbola", "Hyperbola", &["hyperbola"]),
    Logo::new(
        "illumos",
        "illumos",
        &["illumos", "omnios", "openindiana", "smartos", "sunos"],
    ),
    Logo::new("kalilinux", "Kali Linux", &["kali"]),
    Logo::new("kdeneon", "KDE neon", &["neon"]),
    Logo::new("kubuntu", "Kubuntu", &["kubuntu"]),
    Logo::new("lcos", "LCOS", &["lcos"]),
    Logo::new("linux", "Linux", &["linux"]),
    Logo::new("linuxmint", "Linux Mint", &["linuxmint"]),
    Logo::new("locos", "LOC-OS", &["loc-os", "locos"]),
    Logo::new("lubuntu", "Lubuntu", &["lubuntu"]),
    Logo::new("lxle", "LXLE", &["lxle"]),
    Logo::new("macos", "macOS", &["darwin"]),
    Logo::new("mageia", "Mageia", &["mageia"]),
    Logo::new("manjaro", "Manjaro", &["manjaro", "manjaro-arm"]),
    Logo::new("mxlinux", "MX Linux", &["mx"]),
    Logo::new("netbsd", "NetBSD", &["netbsd"]),
    Logo::new("nixos", "NixOS", &["nixos"]),
    Logo::new("nobaralinux", "Nobara", &["nobara"]),
    Logo::new("omarchy", "Omarchy", &["omarchy"]),
    Logo::new("openbsd", "OpenBSD", &["openbsd"]),
    Logo::new("openmandriva", "OpenMandriva", &["openmandriva"]),
    Logo::new("openmediavault", "openmediavault", &["openmediavault"]),
    Logo::new(
        "opensuse",
        "openSUSE",
        &[
            "opensuse",
            "opensuse-leap",
            "opensuse-microos",
            "opensuse-slowroll",
            "opensuse-tumbleweed",
        ],
    ),
    Logo::new("openwrt", "OpenWrt", &["openwrt"]),
    Logo::new("opnsense", "OPNsense", &["opnsense"]),
    Logo::new("osmc", "OSMC", &["osmc"]),
    Logo::new("parabola", "Parabola", &["parabola"]),
    Logo::new("parrotsecurity", "Parrot OS", &["parrot"]),
    Logo::new("pfsense", "pfSense", &["pfsense"]),
    Logo::new("photon", "Photon OS", &["photon"]),
    Logo::new("popos", "Pop!_OS", &["pop"]),
    Logo::new("postmarketos", "postmarketOS", &["postmarketos"]),
    Logo::new("proxmox", "Proxmox VE", &["proxmox"]),
    Logo::new("puppy", "Puppy Linux", &["puppy"]),
    Logo::new("qubesos", "Qubes OS", &["qubes"]),
    Logo::new("rancher", "RancherOS", &["rancheros"]),
    Logo::new("raspberrypi", "Raspberry Pi OS", &["raspbian"]),
    Logo::new("redhat", "Red Hat Enterprise Linux", &["rhel"]),
    Logo::new("rockylinux", "Rocky Linux", &["rocky"]),
    Logo::new("sabayon", "Sabayon", &["sabayon"]),
    Logo::new("slackware", "Slackware", &["slackware"]),
    Logo::new("solus", "Solus", &["solus"]),
    Logo::new("steamdeck", "SteamOS", &["steamos"]),
    Logo::new(
        "suse",
        "SUSE Linux Enterprise",
        &["sled", "sles", "sles_sap", "suse"],
    ),
    Logo::new("synology", "Synology DSM", &["synology"]),
    Logo::new("tails", "Tails", &["tails"]),
    Logo::new("talos", "Talos Linux", &["talos"]),
    Logo::new("trisquel", "Trisquel", &["trisquel"]),
    Logo::new("truenas", "TrueNAS", &["truenas"]),
    Logo::new("tuxedocomputers", "TUXEDO OS", &["tuxedo"]),
    Logo::new("ubuntu", "Ubuntu", &["ubuntu"]),
    Logo::new("unraid", "Unraid", &["unraid"]),
    Logo::new("vanillaos", "Vanilla OS", &["vanilla"]),
    Logo::new("voidlinux", "Void Linux", &["void"]),
    Logo::new("xerolinux", "XeroLinux", &["xerolinux"]),
    Logo::new("xubuntu", "Xubuntu", &["xubuntu"]),
    Logo::new("zorin", "Zorin OS", &["zorin"]),
];

fn slug(id: &str) -> Option<&'static str> {
    LOGOS.iter().find(|l| l.ids.contains(&id)).map(|l| l.slug)
}

/// The logo with this slug, `None` for values from a hand-edited `hosts.toml`.
pub fn logo(slug: &str) -> Option<&'static Logo> {
    LOGOS.iter().find(|l| l.slug == slug)
}

#[cfg(test)]
mod tests {
    //! OS detection from command output.

    use super::*;

    #[test]
    fn os_release_id_wins() {
        let out =
            "PRETTY_NAME=\"Ubuntu 24.04 LTS\"\nNAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nLinux\n";
        assert_eq!(parse(out), Some("ubuntu"));
    }

    #[test]
    fn ids_are_mapped_and_unquoted() {
        assert_eq!(parse("ID=\"rhel\"\nLinux"), Some("redhat"));
        assert_eq!(parse("ID='pop'\nLinux"), Some("popos"));
        assert_eq!(parse("ID=arch\nLinux"), Some("archlinux"));
        assert_eq!(parse("ID=nixos\nLinux"), Some("nixos"));
        assert_eq!(
            parse("ID=lcos\nID_LIKE=\"devuan debian\"\nLinux"),
            Some("lcos")
        );
    }

    #[test]
    fn derivative_falls_back_to_id_like() {
        let out = "ID=\"opensuse-leap\"\nID_LIKE=\"suse opensuse\"\nLinux";
        assert_eq!(parse(out), Some("opensuse"));
        assert_eq!(
            parse("ID=someclone\nID_LIKE=\"rhel centos fedora\"\nLinux"),
            Some("redhat")
        );
    }

    #[test]
    fn unknown_linux_gets_tux() {
        assert_eq!(parse("ID=homebrewdistro\nLinux"), Some("linux"));
    }

    #[test]
    fn appliance_marker_beats_os_release() {
        let out = "ID=proxmox\nPRETTY_NAME=\"Debian GNU/Linux 12\"\nID=debian\nLinux";
        assert_eq!(parse(out), Some("proxmox"));
        let out = "ID=kubuntu\nNAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nLinux";
        assert_eq!(parse(out), Some("kubuntu"));
        assert_eq!(parse("ID=mx\nID=debian\nLinux"), Some("mxlinux"));
    }

    #[test]
    fn kernel_name_without_os_release() {
        assert_eq!(parse("Darwin\n"), Some("macos"));
        assert_eq!(parse("OpenBSD\n"), Some("openbsd"));
        assert_eq!(parse("SunOS\n"), Some("illumos"));
    }

    #[test]
    fn garbage_is_none() {
        assert_eq!(parse(""), None);
        assert_eq!(
            parse(
                "'cat' is not recognized as an internal or external command,\r\noperable program or batch file.\r\n"
            ),
            None
        );
        assert_eq!(parse("Windows_NT\n"), None);
        assert_eq!(parse("ID=../../etc/passwd\nWindows_NT"), None);
    }

    #[test]
    fn slugs_and_ids_are_unique() {
        for (i, l) in LOGOS.iter().enumerate() {
            assert_eq!(logo(l.slug).map(|o| o.title), Some(l.title));
            for id in l.ids {
                let owners = LOGOS.iter().filter(|o| o.ids.contains(id)).count();
                assert_eq!(owners, 1, "{id} is listed twice");
            }
            assert!(
                LOGOS[..i].iter().all(|o| o.slug != l.slug),
                "{} twice",
                l.slug
            );
        }
        assert!(logo("windows").is_none());
    }

    #[test]
    fn search_finds_names_and_ids() {
        let found = |q: &str| -> Vec<&str> {
            LOGOS
                .iter()
                .filter(|l| l.matches(q))
                .map(|l| l.slug)
                .collect()
        };
        assert!(found("pop!").contains(&"popos"));
        assert_eq!(found("rhel"), ["redhat"]);
        assert!(found("").len() == LOGOS.len());
        assert!(found("zzz").is_empty());
    }
}
