//! Target platforms.

/// A native target, spelled os/cpu like `--os linux --cpu amd64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: &'static str,
    pub cpu: &'static str,
}

/// Every desktop/server target the native backend knows.
pub const PLATFORMS: &[Platform] = &[
    Platform {
        os: "linux",
        cpu: "amd64",
    },
    Platform {
        os: "linux",
        cpu: "arm64",
    },
    Platform {
        os: "windows",
        cpu: "amd64",
    },
    Platform {
        os: "macosx",
        cpu: "arm64",
    },
    Platform {
        os: "freebsd",
        cpu: "amd64",
    },
];

impl Platform {
    /// Accepts the common names and aliases; `None` means "the host's".
    pub fn parse(os: Option<&str>, cpu: Option<&str>) -> Result<Platform, String> {
        let os = os.unwrap_or(std::env::consts::OS).to_ascii_lowercase();
        let os = match os.as_str() {
            "macos" | "osx" | "darwin" => "macosx",
            "win" | "win64" => "windows",
            other => other,
        };
        let cpu = cpu.unwrap_or(std::env::consts::ARCH).to_ascii_lowercase();
        let cpu = match cpu.as_str() {
            "x86_64" | "x64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };
        PLATFORMS
            .iter()
            .find(|p| p.os == os && p.cpu == cpu)
            .copied()
            .ok_or_else(|| {
                let all: Vec<String> = PLATFORMS.iter().map(Platform::to_string).collect();
                format!(
                    "no native backend for {os}/{cpu}. Supported: {}",
                    all.join(", ")
                )
            })
    }

    pub fn host() -> Option<Platform> {
        Platform::parse(None, None).ok()
    }

    pub fn exe_suffix(&self) -> &'static str {
        if self.os == "windows" {
            ".exe"
        } else {
            ""
        }
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}/{}", self.os, self.cpu)
    }
}
