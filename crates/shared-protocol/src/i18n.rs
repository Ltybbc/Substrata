//! Centralized English / Russian localization for Substrata Rust crates.
//!
//! Every user-facing string in Rust (system tray menu, built-in preset/mode names,
//! and IPC/backend errors returned to the UI) MUST live here and be mapped through
//! [`TextKey`] + [`tr`] so the compiler enforces 100% translation coverage.

use serde::{Deserialize, Serialize};

/// Supported application UI & system tray locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppLocale {
    #[default]
    En,
    Ru,
}

impl AppLocale {
    /// Encodes the locale as a compact `u8` for lock-free atomic sharing across threads.
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::En => 0,
            Self::Ru => 1,
        }
    }

    /// Decodes a `u8` produced by [`Self::as_u8`], defaulting to [`Self::En`].
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ru,
            _ => Self::En,
        }
    }
}

/// Detects the current OS UI language (`Ru` when Russian is active, otherwise `En`).
pub fn detect_os_locale() -> AppLocale {
    #[cfg(windows)]
    {
        // Primary language ID occupies bits 0..=9 (`LANG_RUSSIAN == 0x19`).
        const LANG_RUSSIAN: u16 = 0x19;
        // SAFETY: `GetUserDefaultUILanguage` takes no pointers and has no preconditions.
        let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        if (lang_id & 0x03FF) == LANG_RUSSIAN {
            return AppLocale::Ru;
        }
        AppLocale::En
    }

    #[cfg(not(windows))]
    {
        for key in ["LC_ALL", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                if val.trim().to_ascii_lowercase().starts_with("ru") {
                    return AppLocale::Ru;
                }
            }
        }
        AppLocale::En
    }
}

/// Exhaustive catalog of all user-facing strings across Substrata Rust binaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextKey {
    // System Tray
    TrayTooltip,
    TrayOpenControlCenter,
    TraySubmenuAtmosphere,
    TraySubmenuShader,
    TraySubmenuMonitorMode,
    TraySubmenuMedia,
    TrayMediaPlayPause,
    TrayMediaNext,
    TrayMediaPrevious,
    TrayMusicPaletteSync,
    TraySubmenuLanguage,
    TrayLanguageEn,
    TrayLanguageRu,
    TrayMuteAudio,
    TrayTakeSnapshot,
    TrayWindowedPreview,
    TrayQuit,

    // Built-in Presets & Fallbacks
    PresetNightRainAurora,
    PresetDeepSpaceWind,
    PresetWarmDrift,
    PresetDefaultCustomName,

    // Built-in Shaders
    ShaderAuroraFlow,
    ShaderBioluminescentField,
    ShaderPhysarum,
    ShaderParticleVortex,

    // Canvas Interaction & Brush Modes
    BrushModeOff,
    BrushModeVortex,
    BrushModeRepel,
    BrushModeObstacle,
    TraySubmenuBrush,
    TrayClearCanvas,

    // Day/Night & Weather Atmosphere Cycle
    TimeOfDayAuto,
    TimeOfDayMorning,
    TimeOfDayDay,
    TimeOfDaySunset,
    TimeOfDayNight,
    WeatherClear,
    WeatherRain,
    WeatherStorm,

    // Monitor Modes
    MonitorModeIndependent,
    MonitorModeUnifiedCanvas,
    MonitorModeMirror,
    MonitorModeLinkedPair,

    // Audio Parameters & Sources
    RainIntensityLight,
    RainIntensityModerate,
    RainIntensityHeavy,
    RainIntensityStorm,
    AmbienceForest,
    AmbienceOcean,
    AmbienceNight,
    AmbienceCity,
    AmbienceCave,
    AudioSourceRain,
    AudioSourceWind,
    AudioSourceFire,
    AudioSourceAmbience,
    AudioSourcePad,
    AudioSourceFile,

    // Video Scaling Modes
    VideoScaleCover,
    VideoScaleFit,
    VideoScaleStretch,

    // Render Modes
    RenderModeDesktopWallpaper,
    RenderModeWindowedPreview,

    // Errors returned to UI / IPC callers
    ErrUnknownPreset,
    ErrBuiltinPresetDelete,
    ErrPresetNotFound,
    ErrAudioSourceNotFound,
    ErrRendererNotConnected,
    ErrQueueSnapshotFailed,
    ErrRendererDroppedSnapshot,
    ErrSnapshotTimeout,
    ErrSnapshotFailed,
    ErrRestartRendererFailed,
    ErrIpcWriteFailed,
    ErrIpcReadFailed,
    ErrRendererDisconnectedBeforeReply,
    ErrPipeBusy,
    ErrDaemonNotRunning,
    ErrConnectPipeFailed,
    ErrWritePipeFrameFailed,
    ErrPipeClosedUnexpectedly,
    ErrReadPipeResponseFailed,
    ErrDaemonTimeout,
    ErrPipeWindowsOnly,
    ErrUnexpectedIpcResponse,
    ErrCreateFolderFailed,
    ErrOpenExplorerFailed,
    ErrVideoOpenFailed,
    ErrMediaControlUnavailable,
    ErrInvalidVideoPath,
    ErrUncPathNotAllowed,
    ErrAutostartUpdateFailed,
    ErrClipDurationInvalid,
    ErrPresetPathInvalid,
    ErrPresetExportFailed,
    ErrPresetImportFailed,
    ErrCustomShaderInvalidExt,
    ErrCustomShaderTooLarge,
    ErrCustomShaderNotFound,
    ErrCustomShaderImportFailed,

    // Performance Guard (Tray & Display Names)
    TrayPerfGuardActive,
    TrayPerfGuardDisabled,
    TrayPerfGuardPausedAll,
    TrayPerfGuardPausedMonitor,
    TrayPerfGuardPausedMonitorProcess,
    TrayPerfGuardThrottled,
    TrayPerfGuardUnknownApp,
    PerfGuardActionPauseAll,
    PerfGuardActionPauseCoveredMonitor,
    PerfGuardActionThrottleFps,

    // Desktop HUD Widgets
    HudNowPlayingHeader,
    HudPausedHeader,
    HudNoMediaTitle,
    HudNoMediaSubtitle,
    HudCpuLabel,
    HudRamLabel,
    HudWeekdayMon,
    HudWeekdayTue,
    HudWeekdayWed,
    HudWeekdayThu,
    HudWeekdayFri,
    HudWeekdaySat,
    HudWeekdaySun,
    HudMonthJan,
    HudMonthFeb,
    HudMonthMar,
    HudMonthApr,
    HudMonthMay,
    HudMonthJun,
    HudMonthJul,
    HudMonthAug,
    HudMonthSep,
    HudMonthOct,
    HudMonthNov,
    HudMonthDec,
    HudSceneHeader,
    HudSceneVoices,
    HudInteractiveOn,
    HudInteractiveOff,
    HudBrushHeader,
    HudBrushObstacleShort,
    HudBrushClearShort,
    HudMoodWaveHeader,
    HudMoodWaiting,
    HudMoodDisabled,
    HudMoodCoverSync,
    HudLockPosLocked,
    HudLockPosUnlocked,

    // Mood 2-color Presets
    MoodPresetCrimsonObsidian,
    MoodPresetGoldTurquoise,
    MoodPresetIvoryIndigo,
    MoodPresetEmeraldNoir,
    MoodPresetAmberViolet,
    MoodPresetDefaultCustomName,

    // Stage 6B: Layer Composer, Post-FX & Audio Modulation Matrix
    OverlaySimNone,
    OverlaySimPhysarum,
    OverlaySimParticleVortex,
    BlendModeAdditive,
    BlendModeScreen,
    BlendModeAlpha,
    ModSourceSubBass,
    ModSourceBass,
    ModSourceMid,
    ModSourceHigh,
    ModSourceSpectralFlux,
    ModSourceOverallRms,
    ModSourceCursorSpeed,
    ModTargetShaderSpeed,
    ModTargetShaderIntensity,
    ModTargetBloomStrength,
    ModTargetChromaticAberration,
    ModTargetHueShift,
    ModTargetOverlayOpacity,
    ModTargetVortexForce,

    // 100 Music Moods: Crimson / Red (14)
    MoodCrimsonFury,
    MoodScarletPulse,
    MoodRubyDrive,
    MoodBloodMoon,
    MoodGarnetRumble,
    MoodEmberStrike,
    MoodMagmaCore,
    MoodInfernoBass,
    MoodCarmineRush,
    MoodRustIron,
    MoodVolcanicAsh,
    MoodBrickFunk,
    MoodVelvetCrimson,
    MoodDarkRose,

    // Amber / Gold / Yellow (15)
    MoodSolarFlare,
    MoodGoldenHour,
    MoodAmberGlow,
    MoodHoneyGroove,
    MoodSaffronBeat,
    MoodCopperSpark,
    MoodSunburstPop,
    MoodWarmVinyl,
    MoodDesertMirage,
    MoodOchreSoul,
    MoodCitrineBounce,
    MoodBronzeRhythm,
    MoodCandlelight,
    MoodApricotBreeze,
    MoodTopazShimmer,

    // Emerald / Jade (14)
    MoodEmeraldMist,
    MoodJadeWhisper,
    MoodMossGarden,
    MoodForestPulse,
    MoodMintDrift,
    MoodPineEcho,
    MoodBorealCalm,
    MoodCloverHop,
    MoodSageHarmony,
    MoodViridianFlow,
    MoodMeadowSoft,
    MoodFernDew,
    MoodOasisChill,
    MoodMatchaLofi,

    // Teal / Turquoise (13)
    MoodTealLagoon,
    MoodTurquoiseWave,
    MoodAquaBreeze,
    MoodSeafoamDream,
    MoodLagoonDrift,
    MoodGlacierCurrent,
    MoodPetrolDepth,
    MoodCoralReef,
    MoodCyanTide,
    MoodCoastalHaze,
    MoodVerdiGlass,
    MoodLiquidTeal,
    MoodMarineQuiet,

    // Cyan / Cobalt / Indigo (14)
    MoodNeonCyan,
    MoodElectricSky,
    MoodCobaltDrive,
    MoodSapphireNight,
    MoodAzureSynth,
    MoodIndigoRain,
    MoodDeepAbyss,
    MoodIceVelocity,
    MoodMidnightBlue,
    MoodCeruleanAir,
    MoodArcticPulse,
    MoodStarlightBlue,
    MoodDenimLoFi,
    MoodRoyalIndigo,

    // Violet / Magenta / Fuchsia (15)
    MoodVioletStorm,
    MoodMagentaRave,
    MoodFuchsiaSpark,
    MoodOrchidDream,
    MoodAmethystHaze,
    MoodPlumVelvet,
    MoodUltraviolet,
    MoodLaserPink,
    MoodDarkwavePulse,
    MoodCosmicLilac,
    MoodBerryPop,
    MoodRoyalPurple,
    MoodIrisTwilight,
    MoodNeonRose,
    MoodPhantomMauve,

    // Contrast Monochrome / Silver / Obsidian (15)
    MoodNoirPiano,
    MoodSilverMist,
    MoodObsidianEcho,
    MoodIvoryKeys,
    MoodGraphiteMinimal,
    MoodAshHorizon,
    MoodPearlSilence,
    MoodChromePulse,
    MoodChalkSketch,
    MoodSlateSolitude,
    MoodSmokeVelvet,
    MoodPlatinumGlow,
    MoodCharcoalBeat,
    MoodQuartzAir,
    MoodFrostMonochrome,
}

/// Complete list of [`TextKey`] variants for automated coverage tests.
pub const ALL_TEXT_KEYS: &[TextKey] = &[
    TextKey::TrayTooltip,
    TextKey::TrayOpenControlCenter,
    TextKey::TraySubmenuAtmosphere,
    TextKey::TraySubmenuShader,
    TextKey::TraySubmenuMonitorMode,
    TextKey::TraySubmenuMedia,
    TextKey::TrayMediaPlayPause,
    TextKey::TrayMediaNext,
    TextKey::TrayMediaPrevious,
    TextKey::TrayMusicPaletteSync,
    TextKey::TraySubmenuLanguage,
    TextKey::TrayLanguageEn,
    TextKey::TrayLanguageRu,
    TextKey::TrayMuteAudio,
    TextKey::TrayTakeSnapshot,
    TextKey::TrayWindowedPreview,
    TextKey::TrayQuit,
    TextKey::PresetNightRainAurora,
    TextKey::PresetDeepSpaceWind,
    TextKey::PresetWarmDrift,
    TextKey::PresetDefaultCustomName,
    TextKey::ShaderAuroraFlow,
    TextKey::ShaderBioluminescentField,
    TextKey::ShaderPhysarum,
    TextKey::ShaderParticleVortex,
    TextKey::BrushModeOff,
    TextKey::BrushModeVortex,
    TextKey::BrushModeRepel,
    TextKey::BrushModeObstacle,
    TextKey::TraySubmenuBrush,
    TextKey::TrayClearCanvas,
    TextKey::TimeOfDayAuto,
    TextKey::TimeOfDayMorning,
    TextKey::TimeOfDayDay,
    TextKey::TimeOfDaySunset,
    TextKey::TimeOfDayNight,
    TextKey::WeatherClear,
    TextKey::WeatherRain,
    TextKey::WeatherStorm,
    TextKey::MonitorModeIndependent,
    TextKey::MonitorModeUnifiedCanvas,
    TextKey::MonitorModeMirror,
    TextKey::MonitorModeLinkedPair,
    TextKey::RainIntensityLight,
    TextKey::RainIntensityModerate,
    TextKey::RainIntensityHeavy,
    TextKey::RainIntensityStorm,
    TextKey::AmbienceForest,
    TextKey::AmbienceOcean,
    TextKey::AmbienceNight,
    TextKey::AmbienceCity,
    TextKey::AmbienceCave,
    TextKey::AudioSourceRain,
    TextKey::AudioSourceWind,
    TextKey::AudioSourceFire,
    TextKey::AudioSourceAmbience,
    TextKey::AudioSourcePad,
    TextKey::AudioSourceFile,
    TextKey::VideoScaleCover,
    TextKey::VideoScaleFit,
    TextKey::VideoScaleStretch,
    TextKey::RenderModeDesktopWallpaper,
    TextKey::RenderModeWindowedPreview,
    TextKey::ErrUnknownPreset,
    TextKey::ErrBuiltinPresetDelete,
    TextKey::ErrPresetNotFound,
    TextKey::ErrAudioSourceNotFound,
    TextKey::ErrRendererNotConnected,
    TextKey::ErrQueueSnapshotFailed,
    TextKey::ErrRendererDroppedSnapshot,
    TextKey::ErrSnapshotTimeout,
    TextKey::ErrSnapshotFailed,
    TextKey::ErrRestartRendererFailed,
    TextKey::ErrIpcWriteFailed,
    TextKey::ErrIpcReadFailed,
    TextKey::ErrRendererDisconnectedBeforeReply,
    TextKey::ErrPipeBusy,
    TextKey::ErrDaemonNotRunning,
    TextKey::ErrConnectPipeFailed,
    TextKey::ErrWritePipeFrameFailed,
    TextKey::ErrPipeClosedUnexpectedly,
    TextKey::ErrReadPipeResponseFailed,
    TextKey::ErrDaemonTimeout,
    TextKey::ErrPipeWindowsOnly,
    TextKey::ErrUnexpectedIpcResponse,
    TextKey::ErrCreateFolderFailed,
    TextKey::ErrOpenExplorerFailed,
    TextKey::ErrVideoOpenFailed,
    TextKey::ErrMediaControlUnavailable,
    TextKey::ErrInvalidVideoPath,
    TextKey::ErrUncPathNotAllowed,
    TextKey::ErrAutostartUpdateFailed,
    TextKey::ErrClipDurationInvalid,
    TextKey::ErrPresetPathInvalid,
    TextKey::ErrPresetExportFailed,
    TextKey::ErrPresetImportFailed,
    TextKey::ErrCustomShaderInvalidExt,
    TextKey::ErrCustomShaderTooLarge,
    TextKey::ErrCustomShaderNotFound,
    TextKey::ErrCustomShaderImportFailed,
    TextKey::TrayPerfGuardActive,
    TextKey::TrayPerfGuardDisabled,
    TextKey::TrayPerfGuardPausedAll,
    TextKey::TrayPerfGuardPausedMonitor,
    TextKey::TrayPerfGuardPausedMonitorProcess,
    TextKey::TrayPerfGuardThrottled,
    TextKey::TrayPerfGuardUnknownApp,
    TextKey::PerfGuardActionPauseAll,
    TextKey::PerfGuardActionPauseCoveredMonitor,
    TextKey::PerfGuardActionThrottleFps,
    TextKey::HudNowPlayingHeader,
    TextKey::HudPausedHeader,
    TextKey::HudNoMediaTitle,
    TextKey::HudNoMediaSubtitle,
    TextKey::HudCpuLabel,
    TextKey::HudRamLabel,
    TextKey::HudWeekdayMon,
    TextKey::HudWeekdayTue,
    TextKey::HudWeekdayWed,
    TextKey::HudWeekdayThu,
    TextKey::HudWeekdayFri,
    TextKey::HudWeekdaySat,
    TextKey::HudWeekdaySun,
    TextKey::HudMonthJan,
    TextKey::HudMonthFeb,
    TextKey::HudMonthMar,
    TextKey::HudMonthApr,
    TextKey::HudMonthMay,
    TextKey::HudMonthJun,
    TextKey::HudMonthJul,
    TextKey::HudMonthAug,
    TextKey::HudMonthSep,
    TextKey::HudMonthOct,
    TextKey::HudMonthNov,
    TextKey::HudMonthDec,
    TextKey::HudSceneHeader,
    TextKey::HudSceneVoices,
    TextKey::HudInteractiveOn,
    TextKey::HudInteractiveOff,
    TextKey::HudBrushHeader,
    TextKey::HudBrushObstacleShort,
    TextKey::HudBrushClearShort,
    TextKey::HudMoodWaveHeader,
    TextKey::HudMoodWaiting,
    TextKey::HudMoodDisabled,
    TextKey::HudMoodCoverSync,
    TextKey::HudLockPosLocked,
    TextKey::HudLockPosUnlocked,
    TextKey::MoodPresetCrimsonObsidian,
    TextKey::MoodPresetGoldTurquoise,
    TextKey::MoodPresetIvoryIndigo,
    TextKey::MoodPresetEmeraldNoir,
    TextKey::MoodPresetAmberViolet,
    TextKey::MoodPresetDefaultCustomName,
    TextKey::MoodCrimsonFury,
    TextKey::MoodScarletPulse,
    TextKey::MoodRubyDrive,
    TextKey::MoodBloodMoon,
    TextKey::MoodGarnetRumble,
    TextKey::MoodEmberStrike,
    TextKey::MoodMagmaCore,
    TextKey::MoodInfernoBass,
    TextKey::MoodCarmineRush,
    TextKey::MoodRustIron,
    TextKey::MoodVolcanicAsh,
    TextKey::MoodBrickFunk,
    TextKey::MoodVelvetCrimson,
    TextKey::MoodDarkRose,
    TextKey::MoodSolarFlare,
    TextKey::MoodGoldenHour,
    TextKey::MoodAmberGlow,
    TextKey::MoodHoneyGroove,
    TextKey::MoodSaffronBeat,
    TextKey::MoodCopperSpark,
    TextKey::MoodSunburstPop,
    TextKey::MoodWarmVinyl,
    TextKey::MoodDesertMirage,
    TextKey::MoodOchreSoul,
    TextKey::MoodCitrineBounce,
    TextKey::MoodBronzeRhythm,
    TextKey::MoodCandlelight,
    TextKey::MoodApricotBreeze,
    TextKey::MoodTopazShimmer,
    TextKey::MoodEmeraldMist,
    TextKey::MoodJadeWhisper,
    TextKey::MoodMossGarden,
    TextKey::MoodForestPulse,
    TextKey::MoodMintDrift,
    TextKey::MoodPineEcho,
    TextKey::MoodBorealCalm,
    TextKey::MoodCloverHop,
    TextKey::MoodSageHarmony,
    TextKey::MoodViridianFlow,
    TextKey::MoodMeadowSoft,
    TextKey::MoodFernDew,
    TextKey::MoodOasisChill,
    TextKey::MoodMatchaLofi,
    TextKey::MoodTealLagoon,
    TextKey::MoodTurquoiseWave,
    TextKey::MoodAquaBreeze,
    TextKey::MoodSeafoamDream,
    TextKey::MoodLagoonDrift,
    TextKey::MoodGlacierCurrent,
    TextKey::MoodPetrolDepth,
    TextKey::MoodCoralReef,
    TextKey::MoodCyanTide,
    TextKey::MoodCoastalHaze,
    TextKey::MoodVerdiGlass,
    TextKey::MoodLiquidTeal,
    TextKey::MoodMarineQuiet,
    TextKey::MoodNeonCyan,
    TextKey::MoodElectricSky,
    TextKey::MoodCobaltDrive,
    TextKey::MoodSapphireNight,
    TextKey::MoodAzureSynth,
    TextKey::MoodIndigoRain,
    TextKey::MoodDeepAbyss,
    TextKey::MoodIceVelocity,
    TextKey::MoodMidnightBlue,
    TextKey::MoodCeruleanAir,
    TextKey::MoodArcticPulse,
    TextKey::MoodStarlightBlue,
    TextKey::MoodDenimLoFi,
    TextKey::MoodRoyalIndigo,
    TextKey::MoodVioletStorm,
    TextKey::MoodMagentaRave,
    TextKey::MoodFuchsiaSpark,
    TextKey::MoodOrchidDream,
    TextKey::MoodAmethystHaze,
    TextKey::MoodPlumVelvet,
    TextKey::MoodUltraviolet,
    TextKey::MoodLaserPink,
    TextKey::MoodDarkwavePulse,
    TextKey::MoodCosmicLilac,
    TextKey::MoodBerryPop,
    TextKey::MoodRoyalPurple,
    TextKey::MoodIrisTwilight,
    TextKey::MoodNeonRose,
    TextKey::MoodPhantomMauve,
    TextKey::MoodNoirPiano,
    TextKey::MoodSilverMist,
    TextKey::MoodObsidianEcho,
    TextKey::MoodIvoryKeys,
    TextKey::MoodGraphiteMinimal,
    TextKey::MoodAshHorizon,
    TextKey::MoodPearlSilence,
    TextKey::MoodChromePulse,
    TextKey::MoodChalkSketch,
    TextKey::MoodSlateSolitude,
    TextKey::MoodSmokeVelvet,
    TextKey::MoodPlatinumGlow,
    TextKey::MoodCharcoalBeat,
    TextKey::MoodQuartzAir,
    TextKey::MoodFrostMonochrome,
    TextKey::OverlaySimNone,
    TextKey::OverlaySimPhysarum,
    TextKey::OverlaySimParticleVortex,
    TextKey::BlendModeAdditive,
    TextKey::BlendModeScreen,
    TextKey::BlendModeAlpha,
    TextKey::ModSourceSubBass,
    TextKey::ModSourceBass,
    TextKey::ModSourceMid,
    TextKey::ModSourceHigh,
    TextKey::ModSourceSpectralFlux,
    TextKey::ModSourceOverallRms,
    TextKey::ModSourceCursorSpeed,
    TextKey::ModTargetShaderSpeed,
    TextKey::ModTargetShaderIntensity,
    TextKey::ModTargetBloomStrength,
    TextKey::ModTargetChromaticAberration,
    TextKey::ModTargetHueShift,
    TextKey::ModTargetOverlayOpacity,
    TextKey::ModTargetVortexForce,
];

/// Resolves a localized static string for `key` in `locale`.
///
/// Both `match` expressions are intentionally exhaustive (no `_` fallback)
/// so the Rust compiler rejects any missing translation at compile time.
pub const fn tr(locale: AppLocale, key: TextKey) -> &'static str {
    let (en, ru) = match key {
        // System Tray
        TextKey::TrayTooltip => (
            "Substrata — Double-click to open Control Center",
            "Substrata — Дважды кликните, чтобы открыть Центр управления",
        ),
        TextKey::TrayOpenControlCenter => (
            "Open Control Center",
            "Открыть Центр управления",
        ),
        TextKey::TraySubmenuAtmosphere => ("Atmosphere", "Атмосфера"),
        TextKey::TraySubmenuShader => ("Shader", "Шейдер"),
        TextKey::TraySubmenuMonitorMode => ("Monitor Mode", "Режим мониторов"),
        TextKey::TraySubmenuMedia => ("Media Controls", "Управление медиа"),
        TextKey::TrayMediaPlayPause => ("Play / Pause", "Воспроизвести / Пауза"),
        TextKey::TrayMediaNext => ("Next Track", "Следующий трек"),
        TextKey::TrayMediaPrevious => ("Previous Track", "Предыдущий трек"),
        TextKey::TrayMusicPaletteSync => (
            "Auto-Palette from Music",
            "Авто-палитра из музыки",
        ),
        TextKey::TraySubmenuLanguage => ("Language", "Язык"),
        TextKey::TrayLanguageEn => ("English", "English"),
        TextKey::TrayLanguageRu => ("Русский", "Русский"),
        TextKey::TrayMuteAudio => ("Mute 3D Audio", "Выключить 3D-звук"),
        TextKey::TrayTakeSnapshot => ("Take Snapshot (PNG)", "Сделать снимок (PNG)"),
        TextKey::TrayWindowedPreview => ("Windowed Preview", "Оконный предпросмотр"),
        TextKey::TrayQuit => ("Quit Substrata", "Выход из Substrata"),

        // Built-in Presets & Fallbacks
        TextKey::PresetNightRainAurora => ("Night Rain & Aurora", "Ночной дождь и сияние"),
        TextKey::PresetDeepSpaceWind => ("Deep Space Wind", "Ветер глубокого космоса"),
        TextKey::PresetWarmDrift => ("Warm Drift", "Тёплый дрейф"),
        TextKey::PresetDefaultCustomName => ("Custom Atmosphere", "Своя атмосфера"),

        // Built-in Shaders
        TextKey::ShaderAuroraFlow => ("Aurora Flow", "Поток Авроры"),
        TextKey::ShaderBioluminescentField => {
            ("Bioluminescent Field", "Биолюминесцентное поле")
        }
        TextKey::ShaderPhysarum => ("Physarum Slime", "Слизевик (Physarum)"),
        TextKey::ShaderParticleVortex => ("Particle Vortex", "Гравитационный вихрь"),

        // Canvas Interaction & Brush Modes
        TextKey::BrushModeOff => ("Off", "Выкл."),
        TextKey::BrushModeVortex => ("Vortex", "Воронка"),
        TextKey::BrushModeRepel => ("Repel", "Отталкивание"),
        TextKey::BrushModeObstacle => ("Obstacle Brush", "Кисть препятствий"),
        TextKey::TraySubmenuBrush => (
            "Desktop Brush (Ctrl+Shift+D)",
            "Кисть обоев (Ctrl+Shift+D)",
        ),
        TextKey::TrayClearCanvas => ("Clear Canvas Obstacles", "Очистить холст"),

        // Day/Night & Weather Atmosphere Cycle
        TextKey::TimeOfDayAuto => ("Auto (Clock)", "Авто (по времени)"),
        TextKey::TimeOfDayMorning => ("Morning", "Утро"),
        TextKey::TimeOfDayDay => ("Day", "День"),
        TextKey::TimeOfDaySunset => ("Sunset", "Закат"),
        TextKey::TimeOfDayNight => ("Night", "Ночь"),
        TextKey::WeatherClear => ("Clear", "Ясно"),
        TextKey::WeatherRain => ("Rain", "Дождь"),
        TextKey::WeatherStorm => ("Storm", "Гроза"),

        // Monitor Modes
        TextKey::MonitorModeIndependent => ("Independent", "Независимый"),
        TextKey::MonitorModeUnifiedCanvas => ("Unified Canvas", "Единый холст"),
        TextKey::MonitorModeMirror => ("Mirror", "Зеркало"),
        TextKey::MonitorModeLinkedPair => ("Linked Pair", "Связанная пара"),

        // Audio Parameters & Sources
        TextKey::RainIntensityLight => ("Light", "Лёгкий"),
        TextKey::RainIntensityModerate => ("Moderate", "Умеренный"),
        TextKey::RainIntensityHeavy => ("Heavy", "Сильный"),
        TextKey::RainIntensityStorm => ("Storm", "Ливень"),
        TextKey::AmbienceForest => ("Forest", "Лес"),
        TextKey::AmbienceOcean => ("Ocean", "Океан"),
        TextKey::AmbienceNight => ("Night", "Ночь"),
        TextKey::AmbienceCity => ("City", "Город"),
        TextKey::AmbienceCave => ("Cave", "Пещера"),
        TextKey::AudioSourceRain => ("Rain", "Дождь"),
        TextKey::AudioSourceWind => ("Wind", "Ветер"),
        TextKey::AudioSourceFire => ("Fire", "Костёр"),
        TextKey::AudioSourceAmbience => ("Nature Ambience", "Среда природы"),
        TextKey::AudioSourcePad => ("Ambient Pad", "Эмбиент-пэд"),
        TextKey::AudioSourceFile => ("Audio File", "Аудиофайл"),

        // Video Scaling Modes
        TextKey::VideoScaleCover => ("Cover", "Заполнение"),
        TextKey::VideoScaleFit => ("Fit", "Вписать"),
        TextKey::VideoScaleStretch => ("Stretch", "Растянуть"),

        // Render Modes
        TextKey::RenderModeDesktopWallpaper => (
            "Desktop Wallpaper (WorkerW)",
            "Обои рабочего стола (WorkerW)",
        ),
        TextKey::RenderModeWindowedPreview => ("Windowed Preview", "Оконный предпросмотр"),

        // Errors returned to UI / IPC callers
        TextKey::ErrUnknownPreset => ("Unknown preset: {id}", "Неизвестный пресет: {id}"),
        TextKey::ErrBuiltinPresetDelete => (
            "Built-in preset '{id}' cannot be deleted",
            "Встроенный пресет «{id}» нельзя удалить",
        ),
        TextKey::ErrPresetNotFound => ("Preset '{id}' not found", "Пресет «{id}» не найден"),
        TextKey::ErrAudioSourceNotFound => (
            "Audio source '{id}' not found",
            "Источник звука «{id}» не найден",
        ),
        TextKey::ErrRendererNotConnected => (
            "Renderer is not connected",
            "Рендерер не подключён",
        ),
        TextKey::ErrQueueSnapshotFailed => (
            "Failed to queue snapshot command",
            "Не удалось поставить команду снимка в очередь",
        ),
        TextKey::ErrRendererDroppedSnapshot => (
            "Renderer dropped snapshot response",
            "Рендерер прервал ответ на снимок",
        ),
        TextKey::ErrSnapshotTimeout => (
            "Snapshot request timed out",
            "Превышено время ожидания снимка",
        ),
        TextKey::ErrSnapshotFailed => ("Snapshot failed: {err}", "Ошибка создания снимка: {err}"),
        TextKey::ErrRestartRendererFailed => (
            "Failed to restart renderer: {err}",
            "Не удалось перезапустить рендерер: {err}",
        ),
        TextKey::ErrIpcWriteFailed => ("IPC write failed: {err}", "Ошибка записи в IPC: {err}"),
        TextKey::ErrIpcReadFailed => ("IPC read error: {err}", "Ошибка чтения IPC: {err}"),
        TextKey::ErrRendererDisconnectedBeforeReply => (
            "Renderer disconnected before replying",
            "Рендерер отключился до отправки ответа",
        ),
        TextKey::ErrPipeBusy => (
            "Substrata core-daemon IPC pipe is busy",
            "Канал IPC процесса core-daemon занят",
        ),
        TextKey::ErrDaemonNotRunning => (
            "core-daemon is not running. Start core-daemon to connect.",
            "core-daemon не запущен. Запустите core-daemon для подключения.",
        ),
        TextKey::ErrConnectPipeFailed => (
            "Failed to connect to core-daemon IPC: {err}",
            "Не удалось подключиться к IPC core-daemon: {err}",
        ),
        TextKey::ErrWritePipeFrameFailed => (
            "Failed writing IPC frame: {err}",
            "Не удалось отправить IPC-фрейм: {err}",
        ),
        TextKey::ErrPipeClosedUnexpectedly => (
            "core-daemon closed the IPC pipe unexpectedly",
            "core-daemon неожиданно закрыл канал IPC",
        ),
        TextKey::ErrReadPipeResponseFailed => (
            "Failed reading IPC response: {err}",
            "Не удалось прочитать ответ IPC: {err}",
        ),
        TextKey::ErrDaemonTimeout => (
            "Timed out waiting for core-daemon response",
            "Превышено время ожидания ответа от core-daemon",
        ),
        TextKey::ErrPipeWindowsOnly => (
            "Named Pipe IPC is only supported on Windows",
            "Именованные каналы IPC поддерживаются только в Windows",
        ),
        TextKey::ErrUnexpectedIpcResponse => (
            "Unexpected IPC response: {resp}",
            "Неожиданный ответ IPC: {resp}",
        ),
        TextKey::ErrCreateFolderFailed => (
            "Failed to create folder {path}: {err}",
            "Не удалось создать папку {path}: {err}",
        ),
        TextKey::ErrOpenExplorerFailed => (
            "Failed to open Explorer: {err}",
            "Не удалось открыть Проводник: {err}",
        ),
        TextKey::ErrVideoOpenFailed => (
            "Failed to open video '{path}': {err}",
            "Не удалось открыть видео «{path}»: {err}",
        ),
        TextKey::ErrMediaControlUnavailable => (
            "No active Windows media session found",
            "Активная медиа-сессия Windows не найдена",
        ),
        TextKey::ErrInvalidVideoPath => (
            "Video file does not exist: {path}",
            "Видеофайл не найден: {path}",
        ),
        TextKey::ErrUncPathNotAllowed => (
            "Network UNC paths (\\\\server\\share) are not allowed for local media files",
            "Сетевые UNC-пути (\\\\server\\share) запрещены для локальных медиафайлов",
        ),
        TextKey::ErrAutostartUpdateFailed => (
            "Failed to update Windows startup entry: {err}",
            "Не удалось обновить автозапуск Windows: {err}",
        ),
        TextKey::ErrClipDurationInvalid => (
            "Clip duration must be 5, 10, or 15 seconds",
            "Длительность клипа должна быть 5, 10 или 15 секунд",
        ),
        TextKey::ErrPresetPathInvalid => (
            "Preset file path must end with .substrata.json",
            "Путь к файлу пресета должен заканчиваться на .substrata.json",
        ),
        TextKey::ErrPresetExportFailed => (
            "Failed to export preset: {err}",
            "Не удалось экспортировать пресет: {err}",
        ),
        TextKey::ErrPresetImportFailed => (
            "Failed to import preset: {err}",
            "Не удалось импортировать пресет: {err}",
        ),
        TextKey::ErrCustomShaderInvalidExt => (
            "Unsupported shader extension (expected .wgsl, .glsl, .frag, or .fs)",
            "Неподдерживаемое расширение шейдера (ожидается .wgsl, .glsl, .frag или .fs)",
        ),
        TextKey::ErrCustomShaderTooLarge => (
            "Shader file exceeds the 256 KB size limit",
            "Размер файла шейдера превышает лимит 256 КБ",
        ),
        TextKey::ErrCustomShaderNotFound => (
            "Shader file not found: {path}",
            "Файл шейдера не найден: {path}",
        ),
        TextKey::ErrCustomShaderImportFailed => (
            "Failed to import custom shader: {err}",
            "Не удалось импортировать пользовательский шейдер: {err}",
        ),

        // Performance Guard
        TextKey::TrayPerfGuardActive => (
            "Performance Guard: Active",
            "Защита производительности: Активен",
        ),
        TextKey::TrayPerfGuardDisabled => (
            "Performance Guard: Off",
            "Защита производительности: Выкл.",
        ),
        TextKey::TrayPerfGuardPausedAll => (
            "Performance Guard: Paused ({process})",
            "Защита производительности: Пауза ({process})",
        ),
        TextKey::TrayPerfGuardPausedMonitor => (
            "Performance Guard: Paused on Monitor #{monitor}",
            "Защита производительности: Пауза на Мониторе #{monitor}",
        ),
        TextKey::TrayPerfGuardPausedMonitorProcess => (
            "Performance Guard: Paused ({process}, Monitor #{monitor})",
            "Защита производительности: Пауза ({process}, Монитор #{monitor})",
        ),
        TextKey::TrayPerfGuardThrottled => (
            "Performance Guard: 15 FPS ({process})",
            "Защита производительности: 15 FPS ({process})",
        ),
        TextKey::TrayPerfGuardUnknownApp => ("Fullscreen app", "Полноэкранное приложение"),
        TextKey::PerfGuardActionPauseAll => ("Pause All Monitors", "Пауза всех мониторов"),
        TextKey::PerfGuardActionPauseCoveredMonitor => {
            ("Pause Covered Monitor", "Пауза перекрытого монитора")
        }
        TextKey::PerfGuardActionThrottleFps => ("Throttle to 15 FPS", "Снизить до 15 FPS"),

        // Desktop HUD Widgets
        TextKey::HudNowPlayingHeader => ("NOW PLAYING", "СЕЙЧАС ИГРАЕТ"),
        TextKey::HudPausedHeader => ("PAUSED", "ПАУЗА"),
        TextKey::HudNoMediaTitle => ("No active media", "Нет активного медиа"),
        TextKey::HudNoMediaSubtitle => (
            "Start music or video playback",
            "Запустите музыку или видео",
        ),
        TextKey::HudCpuLabel => ("CPU", "ЦП"),
        TextKey::HudRamLabel => ("RAM", "ОЗУ"),
        TextKey::HudWeekdayMon => ("Monday", "Понедельник"),
        TextKey::HudWeekdayTue => ("Tuesday", "Вторник"),
        TextKey::HudWeekdayWed => ("Wednesday", "Среда"),
        TextKey::HudWeekdayThu => ("Thursday", "Четверг"),
        TextKey::HudWeekdayFri => ("Friday", "Пятница"),
        TextKey::HudWeekdaySat => ("Saturday", "Суббота"),
        TextKey::HudWeekdaySun => ("Sunday", "Воскресенье"),
        TextKey::HudMonthJan => ("January", "января"),
        TextKey::HudMonthFeb => ("February", "февраля"),
        TextKey::HudMonthMar => ("March", "марта"),
        TextKey::HudMonthApr => ("April", "апреля"),
        TextKey::HudMonthMay => ("May", "мая"),
        TextKey::HudMonthJun => ("June", "июня"),
        TextKey::HudMonthJul => ("July", "июля"),
        TextKey::HudMonthAug => ("August", "августа"),
        TextKey::HudMonthSep => ("September", "сентября"),
        TextKey::HudMonthOct => ("October", "октября"),
        TextKey::HudMonthNov => ("November", "ноября"),
        TextKey::HudMonthDec => ("December", "декабря"),
        TextKey::HudSceneHeader => ("SCENE & ATMOSPHERE", "СЦЕНА И АТМОСФЕРА"),
        TextKey::HudSceneVoices => ("{count} 3D voices", "{count} 3D-голосов"),
        TextKey::HudInteractiveOn => ("HUD: Interactive", "HUD: Активен"),
        TextKey::HudInteractiveOff => ("HUD: Pass-through", "HUD: Сквозной"),
        TextKey::HudBrushHeader => ("DESKTOP BRUSH", "КИСТЬ ОБОЕВ"),
        TextKey::HudBrushObstacleShort => ("Wall", "Стена"),
        TextKey::HudBrushClearShort => ("Clear", "Сброс"),
        TextKey::HudMoodWaveHeader => ("MOOD & WAVE", "НАСТРОЕНИЕ И ВОЛНА"),
        TextKey::HudMoodWaiting => ("Listening for music…", "Ожидание музыки…"),
        TextKey::HudMoodDisabled => ("Mood engine off", "Движок настроения выкл."),
        TextKey::HudMoodCoverSync => ("Synced with cover art", "Синхр. с обложкой"),
        TextKey::HudLockPosLocked => ("Locked", "Закреп."),
        TextKey::HudLockPosUnlocked => ("Move HUD", "Двигать"),

        // Mood 2-color Presets
        TextKey::MoodPresetCrimsonObsidian => ("Crimson & Obsidian", "Багровый и обсидиан"),
        TextKey::MoodPresetGoldTurquoise => ("Gold & Turquoise", "Золотой и бирюзовый"),
        TextKey::MoodPresetIvoryIndigo => ("Ivory & Indigo", "Белый и индиго"),
        TextKey::MoodPresetEmeraldNoir => ("Emerald & Noir", "Изумруд и нуар"),
        TextKey::MoodPresetAmberViolet => ("Amber & Violet", "Янтарь и фиолет"),
        TextKey::MoodPresetDefaultCustomName => ("Custom Pair", "Своя пара"),

        // Crimson / Red (14)
        TextKey::MoodCrimsonFury => ("Crimson Fury", "Багровая ярость"),
        TextKey::MoodScarletPulse => ("Scarlet Pulse", "Алый пульс"),
        TextKey::MoodRubyDrive => ("Ruby Drive", "Рубиновый драйв"),
        TextKey::MoodBloodMoon => ("Blood Moon", "Кровавая луна"),
        TextKey::MoodGarnetRumble => ("Garnet Rumble", "Гранатовый рокот"),
        TextKey::MoodEmberStrike => ("Ember Strike", "Удар углей"),
        TextKey::MoodMagmaCore => ("Magma Core", "Ядро магмы"),
        TextKey::MoodInfernoBass => ("Inferno Bass", "Огненный бас"),
        TextKey::MoodCarmineRush => ("Carmine Rush", "Карминовый напор"),
        TextKey::MoodRustIron => ("Rust & Iron", "Ржавчина и сталь"),
        TextKey::MoodVolcanicAsh => ("Volcanic Ash", "Вулканический пепел"),
        TextKey::MoodBrickFunk => ("Brick Funk", "Кирпичный фанк"),
        TextKey::MoodVelvetCrimson => ("Velvet Crimson", "Бархатный кармин"),
        TextKey::MoodDarkRose => ("Dark Rose", "Тёмная роза"),

        // Amber / Gold / Yellow (15)
        TextKey::MoodSolarFlare => ("Solar Flare", "Солнечная вспышка"),
        TextKey::MoodGoldenHour => ("Golden Hour", "Золотой час"),
        TextKey::MoodAmberGlow => ("Amber Glow", "Янтарное сияние"),
        TextKey::MoodHoneyGroove => ("Honey Groove", "Медовый грув"),
        TextKey::MoodSaffronBeat => ("Saffron Beat", "Шафранный бит"),
        TextKey::MoodCopperSpark => ("Copper Spark", "Медная искра"),
        TextKey::MoodSunburstPop => ("Sunburst Pop", "Солнечный поп"),
        TextKey::MoodWarmVinyl => ("Warm Vinyl", "Тёплый винил"),
        TextKey::MoodDesertMirage => ("Desert Mirage", "Мираж пустыни"),
        TextKey::MoodOchreSoul => ("Ochre Soul", "Охристый соул"),
        TextKey::MoodCitrineBounce => ("Citrine Bounce", "Цитриновый отскок"),
        TextKey::MoodBronzeRhythm => ("Bronze Rhythm", "Бронзовый ритм"),
        TextKey::MoodCandlelight => ("Candlelight", "Свет свечи"),
        TextKey::MoodApricotBreeze => ("Apricot Breeze", "Абрикосовый бриз"),
        TextKey::MoodTopazShimmer => ("Topaz Shimmer", "Топазовый блеск"),

        // Emerald / Jade (14)
        TextKey::MoodEmeraldMist => ("Emerald Mist", "Изумрудная дымка"),
        TextKey::MoodJadeWhisper => ("Jade Whisper", "Нефритовый шёпот"),
        TextKey::MoodMossGarden => ("Moss Garden", "Сад мха"),
        TextKey::MoodForestPulse => ("Forest Pulse", "Пульс леса"),
        TextKey::MoodMintDrift => ("Mint Drift", "Мятный дрейф"),
        TextKey::MoodPineEcho => ("Pine Echo", "Хвойное эхо"),
        TextKey::MoodBorealCalm => ("Boreal Calm", "Северный покой"),
        TextKey::MoodCloverHop => ("Clover Hop", "Клеверный хоп"),
        TextKey::MoodSageHarmony => ("Sage Harmony", "Гармония шалфея"),
        TextKey::MoodViridianFlow => ("Viridian Flow", "Виридианский поток"),
        TextKey::MoodMeadowSoft => ("Meadow Soft", "Луговая мягкость"),
        TextKey::MoodFernDew => ("Fern Dew", "Роса папоротника"),
        TextKey::MoodOasisChill => ("Oasis Chill", "Чилл оазиса"),
        TextKey::MoodMatchaLofi => ("Matcha Lo-Fi", "Матча лоу-фай"),

        // Teal / Turquoise (13)
        TextKey::MoodTealLagoon => ("Teal Lagoon", "Бирюзовая лагуна"),
        TextKey::MoodTurquoiseWave => ("Turquoise Wave", "Аквамариновая волна"),
        TextKey::MoodAquaBreeze => ("Aqua Breeze", "Водный бриз"),
        TextKey::MoodSeafoamDream => ("Seafoam Dream", "Сон морской пены"),
        TextKey::MoodLagoonDrift => ("Lagoon Drift", "Дрейф лагуны"),
        TextKey::MoodGlacierCurrent => ("Glacier Current", "Течение ледника"),
        TextKey::MoodPetrolDepth => ("Petrol Depth", "Глубокий петроль"),
        TextKey::MoodCoralReef => ("Coral Reef", "Коралловый риф"),
        TextKey::MoodCyanTide => ("Cyan Tide", "Лазурный прилив"),
        TextKey::MoodCoastalHaze => ("Coastal Haze", "Прибрежная дымка"),
        TextKey::MoodVerdiGlass => ("Verdi Glass", "Зелёное стекло"),
        TextKey::MoodLiquidTeal => ("Liquid Teal", "Жидкая бирюза"),
        TextKey::MoodMarineQuiet => ("Marine Quiet", "Морская тишина"),

        // Cyan / Cobalt / Indigo (14)
        TextKey::MoodNeonCyan => ("Neon Cyan", "Неоновый циан"),
        TextKey::MoodElectricSky => ("Electric Sky", "Электрическое небо"),
        TextKey::MoodCobaltDrive => ("Cobalt Drive", "Кобальтовый драйв"),
        TextKey::MoodSapphireNight => ("Sapphire Night", "Сапфировая ночь"),
        TextKey::MoodAzureSynth => ("Azure Synth", "Лазурный синт"),
        TextKey::MoodIndigoRain => ("Indigo Rain", "Дождь индиго"),
        TextKey::MoodDeepAbyss => ("Deep Abyss", "Глубокая бездна"),
        TextKey::MoodIceVelocity => ("Ice Velocity", "Ледяная скорость"),
        TextKey::MoodMidnightBlue => ("Midnight Blue", "Полночный синий"),
        TextKey::MoodCeruleanAir => ("Cerulean Air", "Небесный воздух"),
        TextKey::MoodArcticPulse => ("Arctic Pulse", "Арктический пульс"),
        TextKey::MoodStarlightBlue => ("Starlight Blue", "Звёздная синева"),
        TextKey::MoodDenimLoFi => ("Denim Lo-Fi", "Джинсовый лоу-фай"),
        TextKey::MoodRoyalIndigo => ("Royal Indigo", "Королевский индиго"),

        // Violet / Magenta / Fuchsia (15)
        TextKey::MoodVioletStorm => ("Violet Storm", "Фиолетовая буря"),
        TextKey::MoodMagentaRave => ("Magenta Rave", "Маджента рейв"),
        TextKey::MoodFuchsiaSpark => ("Fuchsia Spark", "Искра фуксии"),
        TextKey::MoodOrchidDream => ("Orchid Dream", "Сон орхидеи"),
        TextKey::MoodAmethystHaze => ("Amethyst Haze", "Аметистовая дымка"),
        TextKey::MoodPlumVelvet => ("Plum Velvet", "Сливовый бархат"),
        TextKey::MoodUltraviolet => ("Ultraviolet", "Ультрафиолет"),
        TextKey::MoodLaserPink => ("Laser Pink", "Лазерный розовый"),
        TextKey::MoodDarkwavePulse => ("Darkwave Pulse", "Пульс дарквейва"),
        TextKey::MoodCosmicLilac => ("Cosmic Lilac", "Космическая сирень"),
        TextKey::MoodBerryPop => ("Berry Pop", "Ягодный поп"),
        TextKey::MoodRoyalPurple => ("Royal Purple", "Пурпурный бархат"),
        TextKey::MoodIrisTwilight => ("Iris Twilight", "Сумерки ириса"),
        TextKey::MoodNeonRose => ("Neon Rose", "Неоновая роза"),
        TextKey::MoodPhantomMauve => ("Phantom Mauve", "Призрачный лиловый"),

        // Contrast Monochrome / Silver / Obsidian (15)
        TextKey::MoodNoirPiano => ("Noir Piano", "Нуарное пианино"),
        TextKey::MoodSilverMist => ("Silver Mist", "Серебряная дымка"),
        TextKey::MoodObsidianEcho => ("Obsidian Echo", "Эхо обсидиана"),
        TextKey::MoodIvoryKeys => ("Ivory Keys", "Клавиши из слоновой кости"),
        TextKey::MoodGraphiteMinimal => ("Graphite Minimal", "Графитовый минимал"),
        TextKey::MoodAshHorizon => ("Ash Horizon", "Пепельный горизонт"),
        TextKey::MoodPearlSilence => ("Pearl Silence", "Жемчужная тишина"),
        TextKey::MoodChromePulse => ("Chrome Pulse", "Хромовый пульс"),
        TextKey::MoodChalkSketch => ("Chalk Sketch", "Меловой набросок"),
        TextKey::MoodSlateSolitude => ("Slate Solitude", "Сланцевое уединение"),
        TextKey::MoodSmokeVelvet => ("Smoke Velvet", "Дымчатый бархат"),
        TextKey::MoodPlatinumGlow => ("Platinum Glow", "Платиновый блеск"),
        TextKey::MoodCharcoalBeat => ("Charcoal Beat", "Угольный бит"),
        TextKey::MoodQuartzAir => ("Quartz Air", "Кварцевый воздух"),
        TextKey::MoodFrostMonochrome => ("Frost Monochrome", "Морозный монохром"),

        // Stage 6B: Layer Composer, Post-FX & Audio Modulation Matrix
        TextKey::OverlaySimNone => ("None", "Нет"),
        TextKey::OverlaySimPhysarum => ("Physarum Slime", "Слизевик (Physarum)"),
        TextKey::OverlaySimParticleVortex => ("Particle Vortex", "Гравитационный вихрь"),
        TextKey::BlendModeAdditive => ("Additive", "Аддитивное"),
        TextKey::BlendModeScreen => ("Screen", "Экран"),
        TextKey::BlendModeAlpha => ("Alpha", "Альфа"),
        TextKey::ModSourceSubBass => ("Sub Bass", "Саб-бас"),
        TextKey::ModSourceBass => ("Bass", "Бас"),
        TextKey::ModSourceMid => ("Mid", "Средние"),
        TextKey::ModSourceHigh => ("High", "Высокие"),
        TextKey::ModSourceSpectralFlux => ("Spectral Flux (Kick)", "Спектр. поток (Удар)"),
        TextKey::ModSourceOverallRms => ("Overall RMS", "Общая энергия"),
        TextKey::ModSourceCursorSpeed => ("Cursor Speed", "Скорость курсора"),
        TextKey::ModTargetShaderSpeed => ("Shader Speed", "Скорость шейдера"),
        TextKey::ModTargetShaderIntensity => ("Shader Intensity", "Интенсивность"),
        TextKey::ModTargetBloomStrength => ("Bloom Strength", "Свечение (Bloom)"),
        TextKey::ModTargetChromaticAberration => (
            "Chromatic Aberration",
            "Хроматическая аберрация",
        ),
        TextKey::ModTargetHueShift => ("Hue Shift", "Сдвиг оттенка"),
        TextKey::ModTargetOverlayOpacity => ("Overlay Opacity", "Прозрачность слоя"),
        TextKey::ModTargetVortexForce => ("Vortex Force", "Сила вихря"),
    };

    match locale {
        AppLocale::En => en,
        AppLocale::Ru => ru,
    }
}

/// Formats a localized template string, substituting `{key}` placeholders.
pub fn tr_format(locale: AppLocale, key: TextKey, params: &[(&str, &str)]) -> String {
    let mut out = tr(locale, key).to_string();
    for (name, value) in params {
        let token = format!("{{{name}}}");
        out = out.replace(&token, value);
    }
    out
}

/// Returns a localized display name for built-in presets, or `fallback` for user presets.
pub fn localized_preset_name<'a>(locale: AppLocale, preset_id: &str, fallback: &'a str) -> &'a str {
    match preset_id {
        "night-rain-aurora" => tr(locale, TextKey::PresetNightRainAurora),
        "deep-space-wind" => tr(locale, TextKey::PresetDeepSpaceWind),
        "warm-drift" => tr(locale, TextKey::PresetWarmDrift),
        _ => fallback,
    }
}

/// Returns a localized display name for built-in 2-color mood presets, or `fallback` for custom pairs.
pub fn localized_mood_preset_name<'a>(
    locale: AppLocale,
    preset_id: &str,
    fallback: &'a str,
) -> &'a str {
    match preset_id {
        "crimson-obsidian" => tr(locale, TextKey::MoodPresetCrimsonObsidian),
        "gold-turquoise" => tr(locale, TextKey::MoodPresetGoldTurquoise),
        "ivory-indigo" => tr(locale, TextKey::MoodPresetIvoryIndigo),
        "emerald-noir" => tr(locale, TextKey::MoodPresetEmeraldNoir),
        "amber-violet" => tr(locale, TextKey::MoodPresetAmberViolet),
        _ => fallback,
    }
}

/// Returns a localized weekday name for `chrono_weekday_zero_mon` (`0` = Mon .. `6` = Sun).
pub const fn localized_weekday(locale: AppLocale, chrono_weekday_zero_mon: u32) -> &'static str {
    let key = match chrono_weekday_zero_mon % 7 {
        0 => TextKey::HudWeekdayMon,
        1 => TextKey::HudWeekdayTue,
        2 => TextKey::HudWeekdayWed,
        3 => TextKey::HudWeekdayThu,
        4 => TextKey::HudWeekdayFri,
        5 => TextKey::HudWeekdaySat,
        _ => TextKey::HudWeekdaySun,
    };
    tr(locale, key)
}

/// Returns a localized month name for `month_1_to_12` (`1` = Jan .. `12` = Dec).
pub const fn localized_month(locale: AppLocale, month_1_to_12: u32) -> &'static str {
    let key = match month_1_to_12 {
        1 => TextKey::HudMonthJan,
        2 => TextKey::HudMonthFeb,
        3 => TextKey::HudMonthMar,
        4 => TextKey::HudMonthApr,
        5 => TextKey::HudMonthMay,
        6 => TextKey::HudMonthJun,
        7 => TextKey::HudMonthJul,
        8 => TextKey::HudMonthAug,
        9 => TextKey::HudMonthSep,
        10 => TextKey::HudMonthOct,
        11 => TextKey::HudMonthNov,
        _ => TextKey::HudMonthDec,
    };
    tr(locale, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_text_keys_are_covered_and_non_empty() {
        let mut seen = HashSet::new();
        for &key in ALL_TEXT_KEYS {
            // Exhaustive compile-time guard ensuring `ALL_TEXT_KEYS` includes every variant.
            match key {
                TextKey::TrayTooltip
                | TextKey::TrayOpenControlCenter
                | TextKey::TraySubmenuAtmosphere
                | TextKey::TraySubmenuShader
                | TextKey::TraySubmenuMonitorMode
                | TextKey::TraySubmenuMedia
                | TextKey::TrayMediaPlayPause
                | TextKey::TrayMediaNext
                | TextKey::TrayMediaPrevious
                | TextKey::TrayMusicPaletteSync
                | TextKey::TraySubmenuLanguage
                | TextKey::TrayLanguageEn
                | TextKey::TrayLanguageRu
                | TextKey::TrayMuteAudio
                | TextKey::TrayTakeSnapshot
                | TextKey::TrayWindowedPreview
                | TextKey::TrayQuit
                | TextKey::PresetNightRainAurora
                | TextKey::PresetDeepSpaceWind
                | TextKey::PresetWarmDrift
                | TextKey::PresetDefaultCustomName
                | TextKey::ShaderAuroraFlow
                | TextKey::ShaderBioluminescentField
                | TextKey::ShaderPhysarum
                | TextKey::ShaderParticleVortex
                | TextKey::BrushModeOff
                | TextKey::BrushModeVortex
                | TextKey::BrushModeRepel
                | TextKey::BrushModeObstacle
                | TextKey::TraySubmenuBrush
                | TextKey::TrayClearCanvas
                | TextKey::TimeOfDayAuto
                | TextKey::TimeOfDayMorning
                | TextKey::TimeOfDayDay
                | TextKey::TimeOfDaySunset
                | TextKey::TimeOfDayNight
                | TextKey::WeatherClear
                | TextKey::WeatherRain
                | TextKey::WeatherStorm
                | TextKey::MonitorModeIndependent
                | TextKey::MonitorModeUnifiedCanvas
                | TextKey::MonitorModeMirror
                | TextKey::MonitorModeLinkedPair
                | TextKey::RainIntensityLight
                | TextKey::RainIntensityModerate
                | TextKey::RainIntensityHeavy
                | TextKey::RainIntensityStorm
                | TextKey::AmbienceForest
                | TextKey::AmbienceOcean
                | TextKey::AmbienceNight
                | TextKey::AmbienceCity
                | TextKey::AmbienceCave
                | TextKey::AudioSourceRain
                | TextKey::AudioSourceWind
                | TextKey::AudioSourceFire
                | TextKey::AudioSourceAmbience
                | TextKey::AudioSourcePad
                | TextKey::AudioSourceFile
                | TextKey::VideoScaleCover
                | TextKey::VideoScaleFit
                | TextKey::VideoScaleStretch
                | TextKey::RenderModeDesktopWallpaper
                | TextKey::RenderModeWindowedPreview
                | TextKey::ErrUnknownPreset
                | TextKey::ErrBuiltinPresetDelete
                | TextKey::ErrPresetNotFound
                | TextKey::ErrAudioSourceNotFound
                | TextKey::ErrRendererNotConnected
                | TextKey::ErrQueueSnapshotFailed
                | TextKey::ErrRendererDroppedSnapshot
                | TextKey::ErrSnapshotTimeout
                | TextKey::ErrSnapshotFailed
                | TextKey::ErrRestartRendererFailed
                | TextKey::ErrIpcWriteFailed
                | TextKey::ErrIpcReadFailed
                | TextKey::ErrRendererDisconnectedBeforeReply
                | TextKey::ErrPipeBusy
                | TextKey::ErrDaemonNotRunning
                | TextKey::ErrConnectPipeFailed
                | TextKey::ErrWritePipeFrameFailed
                | TextKey::ErrPipeClosedUnexpectedly
                | TextKey::ErrReadPipeResponseFailed
                | TextKey::ErrDaemonTimeout
                | TextKey::ErrPipeWindowsOnly
                | TextKey::ErrUnexpectedIpcResponse
                | TextKey::ErrCreateFolderFailed
                | TextKey::ErrOpenExplorerFailed
                | TextKey::ErrVideoOpenFailed
                | TextKey::ErrMediaControlUnavailable
                | TextKey::ErrInvalidVideoPath
                | TextKey::ErrUncPathNotAllowed
                | TextKey::ErrAutostartUpdateFailed
                | TextKey::ErrClipDurationInvalid
                | TextKey::ErrPresetPathInvalid
                | TextKey::ErrPresetExportFailed
                | TextKey::ErrPresetImportFailed
                | TextKey::ErrCustomShaderInvalidExt
                | TextKey::ErrCustomShaderTooLarge
                | TextKey::ErrCustomShaderNotFound
                | TextKey::ErrCustomShaderImportFailed
                | TextKey::TrayPerfGuardActive
                | TextKey::TrayPerfGuardDisabled
                | TextKey::TrayPerfGuardPausedAll
                | TextKey::TrayPerfGuardPausedMonitor
                | TextKey::TrayPerfGuardPausedMonitorProcess
                | TextKey::TrayPerfGuardThrottled
                | TextKey::TrayPerfGuardUnknownApp
                | TextKey::PerfGuardActionPauseAll
                | TextKey::PerfGuardActionPauseCoveredMonitor
                | TextKey::PerfGuardActionThrottleFps
                | TextKey::HudNowPlayingHeader
                | TextKey::HudPausedHeader
                | TextKey::HudNoMediaTitle
                | TextKey::HudNoMediaSubtitle
                | TextKey::HudCpuLabel
                | TextKey::HudRamLabel
                | TextKey::HudWeekdayMon
                | TextKey::HudWeekdayTue
                | TextKey::HudWeekdayWed
                | TextKey::HudWeekdayThu
                | TextKey::HudWeekdayFri
                | TextKey::HudWeekdaySat
                | TextKey::HudWeekdaySun
                | TextKey::HudMonthJan
                | TextKey::HudMonthFeb
                | TextKey::HudMonthMar
                | TextKey::HudMonthApr
                | TextKey::HudMonthMay
                | TextKey::HudMonthJun
                | TextKey::HudMonthJul
                | TextKey::HudMonthAug
                | TextKey::HudMonthSep
                | TextKey::HudMonthOct
                | TextKey::HudMonthNov
                | TextKey::HudMonthDec
                | TextKey::HudSceneHeader
                | TextKey::HudSceneVoices
                | TextKey::HudInteractiveOn
                | TextKey::HudInteractiveOff
                | TextKey::HudBrushHeader
                | TextKey::HudBrushObstacleShort
                | TextKey::HudBrushClearShort
                | TextKey::HudMoodWaveHeader
                | TextKey::HudMoodWaiting
                | TextKey::HudMoodDisabled
                | TextKey::HudMoodCoverSync
                | TextKey::HudLockPosLocked
                | TextKey::HudLockPosUnlocked
                | TextKey::MoodPresetCrimsonObsidian
                | TextKey::MoodPresetGoldTurquoise
                | TextKey::MoodPresetIvoryIndigo
                | TextKey::MoodPresetEmeraldNoir
                | TextKey::MoodPresetAmberViolet
                | TextKey::MoodPresetDefaultCustomName
                | TextKey::MoodCrimsonFury
                | TextKey::MoodScarletPulse
                | TextKey::MoodRubyDrive
                | TextKey::MoodBloodMoon
                | TextKey::MoodGarnetRumble
                | TextKey::MoodEmberStrike
                | TextKey::MoodMagmaCore
                | TextKey::MoodInfernoBass
                | TextKey::MoodCarmineRush
                | TextKey::MoodRustIron
                | TextKey::MoodVolcanicAsh
                | TextKey::MoodBrickFunk
                | TextKey::MoodVelvetCrimson
                | TextKey::MoodDarkRose
                | TextKey::MoodSolarFlare
                | TextKey::MoodGoldenHour
                | TextKey::MoodAmberGlow
                | TextKey::MoodHoneyGroove
                | TextKey::MoodSaffronBeat
                | TextKey::MoodCopperSpark
                | TextKey::MoodSunburstPop
                | TextKey::MoodWarmVinyl
                | TextKey::MoodDesertMirage
                | TextKey::MoodOchreSoul
                | TextKey::MoodCitrineBounce
                | TextKey::MoodBronzeRhythm
                | TextKey::MoodCandlelight
                | TextKey::MoodApricotBreeze
                | TextKey::MoodTopazShimmer
                | TextKey::MoodEmeraldMist
                | TextKey::MoodJadeWhisper
                | TextKey::MoodMossGarden
                | TextKey::MoodForestPulse
                | TextKey::MoodMintDrift
                | TextKey::MoodPineEcho
                | TextKey::MoodBorealCalm
                | TextKey::MoodCloverHop
                | TextKey::MoodSageHarmony
                | TextKey::MoodViridianFlow
                | TextKey::MoodMeadowSoft
                | TextKey::MoodFernDew
                | TextKey::MoodOasisChill
                | TextKey::MoodMatchaLofi
                | TextKey::MoodTealLagoon
                | TextKey::MoodTurquoiseWave
                | TextKey::MoodAquaBreeze
                | TextKey::MoodSeafoamDream
                | TextKey::MoodLagoonDrift
                | TextKey::MoodGlacierCurrent
                | TextKey::MoodPetrolDepth
                | TextKey::MoodCoralReef
                | TextKey::MoodCyanTide
                | TextKey::MoodCoastalHaze
                | TextKey::MoodVerdiGlass
                | TextKey::MoodLiquidTeal
                | TextKey::MoodMarineQuiet
                | TextKey::MoodNeonCyan
                | TextKey::MoodElectricSky
                | TextKey::MoodCobaltDrive
                | TextKey::MoodSapphireNight
                | TextKey::MoodAzureSynth
                | TextKey::MoodIndigoRain
                | TextKey::MoodDeepAbyss
                | TextKey::MoodIceVelocity
                | TextKey::MoodMidnightBlue
                | TextKey::MoodCeruleanAir
                | TextKey::MoodArcticPulse
                | TextKey::MoodStarlightBlue
                | TextKey::MoodDenimLoFi
                | TextKey::MoodRoyalIndigo
                | TextKey::MoodVioletStorm
                | TextKey::MoodMagentaRave
                | TextKey::MoodFuchsiaSpark
                | TextKey::MoodOrchidDream
                | TextKey::MoodAmethystHaze
                | TextKey::MoodPlumVelvet
                | TextKey::MoodUltraviolet
                | TextKey::MoodLaserPink
                | TextKey::MoodDarkwavePulse
                | TextKey::MoodCosmicLilac
                | TextKey::MoodBerryPop
                | TextKey::MoodRoyalPurple
                | TextKey::MoodIrisTwilight
                | TextKey::MoodNeonRose
                | TextKey::MoodPhantomMauve
                | TextKey::MoodNoirPiano
                | TextKey::MoodSilverMist
                | TextKey::MoodObsidianEcho
                | TextKey::MoodIvoryKeys
                | TextKey::MoodGraphiteMinimal
                | TextKey::MoodAshHorizon
                | TextKey::MoodPearlSilence
                | TextKey::MoodChromePulse
                | TextKey::MoodChalkSketch
                | TextKey::MoodSlateSolitude
                | TextKey::MoodSmokeVelvet
                | TextKey::MoodPlatinumGlow
                | TextKey::MoodCharcoalBeat
                | TextKey::MoodQuartzAir
                | TextKey::MoodFrostMonochrome
                | TextKey::OverlaySimNone
                | TextKey::OverlaySimPhysarum
                | TextKey::OverlaySimParticleVortex
                | TextKey::BlendModeAdditive
                | TextKey::BlendModeScreen
                | TextKey::BlendModeAlpha
                | TextKey::ModSourceSubBass
                | TextKey::ModSourceBass
                | TextKey::ModSourceMid
                | TextKey::ModSourceHigh
                | TextKey::ModSourceSpectralFlux
                | TextKey::ModSourceOverallRms
                | TextKey::ModSourceCursorSpeed
                | TextKey::ModTargetShaderSpeed
                | TextKey::ModTargetShaderIntensity
                | TextKey::ModTargetBloomStrength
                | TextKey::ModTargetChromaticAberration
                | TextKey::ModTargetHueShift
                | TextKey::ModTargetOverlayOpacity
                | TextKey::ModTargetVortexForce => {}
            }
            assert!(seen.insert(key), "Duplicate TextKey in ALL_TEXT_KEYS: {key:?}");

            let en = tr(AppLocale::En, key);
            let ru = tr(AppLocale::Ru, key);
            assert!(!en.trim().is_empty(), "Empty EN translation for {key:?}");
            assert!(!ru.trim().is_empty(), "Empty RU translation for {key:?}");
        }
    }

    #[test]
    fn tr_format_and_preset_localization_work() {
        let msg = tr_format(
            AppLocale::Ru,
            TextKey::ErrPresetNotFound,
            &[("id", "custom-1")],
        );
        assert_eq!(msg, "Пресет «custom-1» не найден");

        assert_eq!(
            localized_preset_name(AppLocale::Ru, "night-rain-aurora", "Night Rain & Aurora"),
            "Ночной дождь и сияние"
        );
        assert_eq!(
            localized_preset_name(AppLocale::Ru, "my-custom", "My Custom"),
            "My Custom"
        );
    }

    #[test]
    fn locale_u8_roundtrip() {
        assert_eq!(AppLocale::from_u8(AppLocale::En.as_u8()), AppLocale::En);
        assert_eq!(AppLocale::from_u8(AppLocale::Ru.as_u8()), AppLocale::Ru);
    }
}
