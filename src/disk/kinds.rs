//! What a file is for: one kind for each, by the folder it is in, and only
//! then by its extension.

use std::ffi::OsStr;
use std::path::Path;

/// In the order they are saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Games,
    Models,
    Video,
    Media,
    Code,
    Caches,
    Programs,
    Archives,
    Documents,
    Other,
}

pub const N: usize = 10;

impl Kind {
    pub const ALL: [Kind; N] = [
        Kind::Games,
        Kind::Models,
        Kind::Video,
        Kind::Media,
        Kind::Code,
        Kind::Caches,
        Kind::Programs,
        Kind::Archives,
        Kind::Documents,
        Kind::Other,
    ];

    /// As the screen calls it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Games => "Juegos",
            Kind::Models => "Modelos de IA",
            Kind::Video => "Vídeo",
            Kind::Media => "Fotos y audio",
            Kind::Code => "Código y compilación",
            Kind::Caches => "Cachés",
            Kind::Programs => "Programas y sistema",
            Kind::Archives => "Comprimidos e imágenes de disco",
            Kind::Documents => "Documentos",
            Kind::Other => "Otros",
        }
    }

    /// In one word, for the mini window.
    pub fn short(self) -> &'static str {
        match self {
            Kind::Models => "Modelos",
            Kind::Media => "Fotos",
            Kind::Code => "Código",
            Kind::Programs => "Sistema",
            Kind::Archives => "Comprimidos",
            _ => self.name(),
        }
    }
}

const GAME_FOLDERS: &[&str] = &[
    "steamapps",
    ".steam",
    ".minecraft",
    "Heroic",
    "lutris",
    "Games",
    "PrismLauncher",
];

/// Windows' own: the stores' and launchers' folders of games.
const WINDOWS_GAME_FOLDERS: &[&str] = &[
    "Riot Games",
    "Epic Games",
    "XboxGames",
    "GOG Games",
    "EA Games",
    "Ubisoft Game Launcher",
    "Battle.net",
];

/// Windows' folders of the system and of programs, at a volume's root.
const WINDOWS_PROGRAM_ROOTS: &[&str] = &[
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
];

/// Windows' caches, wherever they are.
const WINDOWS_CACHE_FOLDERS: &[&str] = &[
    "INetCache",
    "D3DSCache",
    "DXCache",
    "GLCache",
    "Code Cache",
    "GPUCache",
    "CrashDumps",
];

const MODEL_FOLDERS: &[&str] = &["huggingface", ".ollama", ".lmstudio", "lm-studio"];

const CODE_FOLDERS: &[&str] = &[
    "node_modules",
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    ".cargo",
    ".rustup",
    ".npm",
    ".npm-global",
    ".gradle",
    ".m2",
    ".bun",
    ".nuget",
    ".vscode",
    ".android",
    "jdks",
];

const CACHE_FOLDERS: &[&str] = &[".cache", "Cache", "CacheStorage", ".thumbnails"];

const PROGRAM_PATHS: &[&str] = &[
    "/usr", "/opt", "/etc", "/boot", "/root", "/srv", "/bin", "/lib", "/lib64", "/sbin", "/var",
];

const SHARE_OR_LIB: &[&str] = &["lib", "share"];
const SHARE_OR_CACHE: &[&str] = &["share", ".cache"];

const MODEL_EXTS: &[&str] = &["gguf", "safetensors", "ckpt", "onnx", "pth", "pt", "ggml"];

const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "webm", "avi", "mov", "m4v", "wmv", "flv", "mpg", "mpeg", "m2ts",
];

const MEDIA_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "heif", "bmp", "tif", "tiff", "svg",
    "psd", "xcf", "kra", "raw", "cr2", "cr3", "nef", "arw", "dng", "mp3", "flac", "ogg", "opus",
    "wav", "m4a", "aac", "wma", "aup3",
];

const CODE_EXTS: &[&str] = &[
    "rs", "c", "h", "cpp", "hpp", "cc", "go", "py", "js", "mjs", "ts", "tsx", "jsx", "java", "kt",
    "swift", "rb", "php", "cs", "lua", "sh", "zig", "o", "a", "so", "rlib", "rmeta", "d", "class",
    "jar", "wasm", "html", "css", "scss", "json", "toml", "yaml", "yml", "sql", "ipynb",
];

const ARCHIVE_EXTS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "zst", "bz2", "lz4", "iso", "img", "qcow2",
    "vdi", "vmdk", "vhd", "vhdx", "deb", "rpm", "appimage", "dmg", "cab",
];

/// Programs, and Windows' own files (`pagefile.sys`).
const PROGRAM_EXTS: &[&str] = &["exe", "dll", "sys", "msi", "msix", "appx"];

const DOCUMENT_EXTS: &[&str] = &[
    "pdf", "doc", "docx", "odt", "rtf", "txt", "md", "epub", "mobi", "xls", "xlsx", "ods", "csv",
    "tsv", "ppt", "pptx", "odp", "tex",
];

/// Windows' names are the same in any case.
fn same(value: &OsStr, expected: &str) -> bool {
    if cfg!(windows) {
        value.eq_ignore_ascii_case(expected)
    } else {
        value == OsStr::new(expected)
    }
}

fn is(value: Option<&OsStr>, expected: &str) -> bool {
    value.is_some_and(|v| same(v, expected))
}

fn one_of(value: Option<&OsStr>, list: &[&str]) -> bool {
    value.is_some_and(|v| list.iter().any(|&s| same(v, s)))
}

/// The name of a folder right at a volume's root, as `Windows` in `C:\Windows`.
fn at_root(path: &Path) -> Option<&OsStr> {
    use std::path::Component;
    let mut names = path.components().filter_map(|c| match c {
        Component::Normal(n) => Some(n),
        _ => None,
    });
    let first = names.next();
    names.next().is_none().then_some(first).flatten()
}

/// Windows' own rules, where Linux has none: none of them is asked there.
fn windows(name: Option<&OsStr>, above: Option<&OsStr>, path: &Path) -> Option<Kind> {
    if !cfg!(windows) {
        return None;
    }
    if one_of(name, WINDOWS_GAME_FOLDERS) {
        Some(Kind::Games)
    } else if one_of(name, WINDOWS_CACHE_FOLDERS)
        || (is(name, "Temp") && (is(above, "Local") || is(above, "Windows")))
    {
        Some(Kind::Caches)
    } else if one_of(at_root(path), WINDOWS_PROGRAM_ROOTS)
        || is(name, "WindowsApps")
        || (is(name, "Programs") && is(above, "Local"))
    {
        Some(Kind::Programs)
    } else {
        None
    }
}

fn program_path(path: &Path) -> bool {
    PROGRAM_PATHS.iter().any(|&p| path == Path::new(p))
}

fn in_table(table: &[&str], ext: &str) -> bool {
    table.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

/// The kind of everything in the folder `path`, when the folder tells it.
/// `parent` is what this said of the folder above.
pub fn folder(parent: Option<Kind>, path: &Path) -> Option<Kind> {
    if matches!(parent, Some(Kind::Games | Kind::Models | Kind::Code)) {
        return parent;
    }
    let name = path.file_name();
    let above = path.parent().and_then(Path::file_name);

    let found = if let Some(kind) = windows(name, above, path) {
        Some(kind)
    } else if one_of(name, GAME_FOLDERS) || (is(name, "Steam") && is(above, "share")) {
        Some(Kind::Games)
    } else if one_of(name, MODEL_FOLDERS)
        || (is(name, "ollama") && one_of(above, SHARE_OR_LIB))
        || ((is(name, "llama.cpp") || is(name, "torch")) && is(above, ".cache"))
        || (is(name, "models") && is(above, "ComfyUI"))
    {
        Some(Kind::Models)
    } else if one_of(name, CODE_FOLDERS)
        || (is(name, "target") && parent.is_none())
        || (is(name, "pkg") && is(above, "go"))
        || ((is(name, "pnpm") || is(name, "uv")) && one_of(above, SHARE_OR_CACHE))
        || (is(name, "pip") && is(above, ".cache"))
    {
        Some(Kind::Code)
    } else if one_of(name, CACHE_FOLDERS) || path == Path::new("/var/cache") {
        Some(Kind::Caches)
    } else if program_path(path)
        || (is(name, "flatpak") && one_of(above, SHARE_OR_LIB))
        || is(name, "Applications")
        || ((is(name, "bin") || is(name, "lib")) && is(above, ".local"))
    {
        Some(Kind::Programs)
    } else {
        None
    };

    found.or(parent)
}

/// The kind of a file by its extension.
pub fn extension(name: &OsStr) -> Kind {
    let Some(ext) = Path::new(name).extension().and_then(OsStr::to_str) else {
        return Kind::Other;
    };
    if in_table(MODEL_EXTS, ext) {
        Kind::Models
    } else if in_table(VIDEO_EXTS, ext) {
        Kind::Video
    } else if in_table(MEDIA_EXTS, ext) {
        Kind::Media
    } else if in_table(CODE_EXTS, ext) {
        Kind::Code
    } else if in_table(ARCHIVE_EXTS, ext) {
        Kind::Archives
    } else if in_table(PROGRAM_EXTS, ext) {
        Kind::Programs
    } else if in_table(DOCUMENT_EXTS, ext) {
        Kind::Documents
    } else {
        Kind::Other
    }
}

/// The kind of the file at `path`, an absolute path.
pub fn kind(path: &Path) -> Kind {
    let mut found = None;
    if let Some(dir) = path.parent() {
        let mut above: Vec<&Path> = dir.ancestors().collect();
        above.reverse();
        for p in above {
            found = folder(found, p);
        }
    }
    found.unwrap_or_else(|| path.file_name().map_or(Kind::Other, extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_rules() {
        assert_eq!(
            kind(Path::new(
                "/home/ana/.steam/steam/steamapps/common/Game/player.json"
            )),
            Kind::Games
        );
        assert_eq!(
            kind(Path::new("/home/ana/.cache/huggingface/models/llama.gguf")),
            Kind::Models
        );
        assert_eq!(
            kind(Path::new("/home/ana/.cache/mozilla/x.mp4")),
            Kind::Caches
        );
        assert_eq!(
            kind(Path::new("/home/ana/proj/target/debug/libx.rlib")),
            Kind::Code
        );
        assert_eq!(kind(Path::new("/usr/share/wall/a.png")), Kind::Programs);
        assert_eq!(kind(Path::new("/usr/lib/node_modules/x.js")), Kind::Code);
    }

    #[test]
    fn extension_rules() {
        assert_eq!(kind(Path::new("/home/ana/Videos/A.MKV")), Kind::Video);
        assert_eq!(kind(Path::new("/home/ana/a.tar.gz")), Kind::Archives);
        assert_eq!(kind(Path::new("/home/ana/README")), Kind::Other);
        assert_eq!(kind(Path::new("/home/ana/.bashrc")), Kind::Other);
    }

    #[cfg(windows)]
    #[test]
    fn windows_rules() {
        let k = |p: &str| kind(Path::new(p));
        assert_eq!(k(r"\\?\C:\Windows\WinSxS\x\a.png"), Kind::Programs);
        assert_eq!(k(r"C:\Program Files (x86)\App\data.bin"), Kind::Programs);
        assert_eq!(k(r"C:\Windows\Temp\a.mp4"), Kind::Caches);
        assert_eq!(k(r"C:\Users\ana\AppData\Local\Temp\a.zip"), Kind::Caches);
        assert_eq!(
            k(r"C:\Users\ana\AppData\Local\Programs\App\a.png"),
            Kind::Programs
        );
        assert_eq!(k(r"C:\Riot Games\Game\a.wad"), Kind::Games);
        assert_eq!(k(r"D:\SteamLibrary\SteamApps\common\G\a.mp4"), Kind::Games);
        // a folder of that name deeper in is not the system's
        assert_eq!(k(r"C:\Users\ana\Windows\a.mp4"), Kind::Video);
        assert_eq!(k(r"C:\pagefile.sys"), Kind::Programs);
    }

    #[test]
    fn all_is_ordered() {
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(k as usize, i);
        }
    }
}
