//! Linux desktop metadata, checked against the freedesktop category registry.

use super::{LinuxRelease, Table};

// https://specifications.freedesktop.org/menu/latest/category-registry.html
const MAIN: &str = "AudioVideo Audio Video Development Education HealthFitness Game Graphics Network Office Science Settings System Utility";
// https://specifications.freedesktop.org/menu/latest/additional-category-registry.html
const ADDITIONAL: &str = "Building Debugger IDE GUIDesigner Profiling RevisionControl Translation Calendar ContactManagement Database Dictionary Chart Email Finance FlowChart PDA ProjectManagement Presentation Spreadsheet WordProcessor 2DGraphics VectorGraphics RasterGraphics 3DGraphics Scanning OCR Photography Publishing Viewer TextTools DesktopSettings HardwareSettings Printing PackageManager Dialup InstantMessaging Chat IRCClient Feed FileTransfer HamRadio News P2P RemoteAccess Telephony TelephonyTools VideoConference WebBrowser WebDevelopment Midi Mixer Sequencer Tuner TV AudioVideoEditing Player Recorder DiscBurning ActionGame AdventureGame ArcadeGame BoardGame BlocksGame CardGame KidsGame LogicGame RolePlaying Shooter Simulation SportsGame StrategyGame LauncherStore GameTool Exercise Medication Mindfulness Nutrition CareProvider Sleep Art Construction Music Languages ArtificialIntelligence Astronomy Biology Chemistry ComputerScience DataVisualization Economy Electricity Geography Geology Geoscience History Humanities ImageProcessing Literature Maps Math NumericalAnalysis MedicalSoftware Physics Robotics Spirituality Sports ParallelComputing Amusement Archiving Compression Electronics Emulator Engineering FileTools FileManager TerminalEmulator Filesystem Monitor Security Accessibility Calculator Clock TextEditor Documentation Adult Core KDE COSMIC GNOME LXQt XFCE DDE GTK Qt Motif Java ConsoleOnly";

pub(super) fn read(table: Option<Table<'_>>) -> Result<LinuxRelease, String> {
    let Some(table) = table else {
        return Ok(LinuxRelease::default());
    };
    let invalid = |key: &str, rule: &str| {
        format!(
            "product config {}: `{}` {rule}",
            table.file.display(),
            table.key(key)
        )
    };
    let comment = table.string("comment")?;
    let mut categories = Vec::new();
    if let Some(value) = table.table.get("categories") {
        let error = || {
            invalid(
                "categories",
                "must be a list of distinct registered categories with at least one main category",
            )
        };
        for value in value.as_array().ok_or_else(error)? {
            let value = value.as_str().ok_or_else(error)?;
            if !MAIN
                .split_whitespace()
                .chain(ADDITIONAL.split_whitespace())
                .any(|category| category == value)
                || categories.iter().any(|category| category == value)
            {
                return Err(error());
            }
            categories.push(value.to_owned());
        }
        if !categories
            .iter()
            .any(|category| MAIN.split_whitespace().any(|main| main == category))
        {
            return Err(error());
        }
        // Audio and Video are main categories, but the registry requires
        // AudioVideo alongside either one.
        if categories
            .iter()
            .any(|category| matches!(category.as_str(), "Audio" | "Video"))
            && !categories.iter().any(|category| category == "AudioVideo")
        {
            return Err(invalid(
                "categories",
                "must include AudioVideo alongside Audio or Video",
            ));
        }
    }
    let metainfo = table
        .string("metainfo")?
        .map(|value| {
            if std::path::Path::new(&value).is_absolute() {
                return Err(invalid("metainfo", "must be relative to the config file"));
            }
            let path = table
                .file
                .parent()
                .unwrap_or(std::path::Path::new(""))
                .join(value);
            if !path.is_file() {
                return Err(invalid("metainfo", "must name an existing readable file"));
            }
            std::fs::File::open(&path)
                .and_then(|_| path.canonicalize())
                .map_err(|_| invalid("metainfo", "must name an existing readable file"))
        })
        .transpose()?;
    Ok(LinuxRelease {
        network: table.bool("network", false)?,
        comment,
        categories,
        metainfo,
    })
}
