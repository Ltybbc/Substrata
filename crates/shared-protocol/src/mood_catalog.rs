//! 100-mood acoustic catalog, full-spectrum palette synthesis, and 2-color preset builder.
//!
//! Pure, zero-OS, zero-allocation classification used identically by `audio-engine`,
//! `core-daemon`, and `renderer-native`. Every mood label flows exclusively through
//! [`crate::i18n::tr`] so EN and RU stay strictly synchronized.

use crate::i18n::{tr, AppLocale, TextKey};

/// 7-dimensional normalized acoustic feature vector (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AcousticFeatures {
    pub energy: f32,
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub centroid: f32,
    pub flux: f32,
    pub warmth: f32,
}

impl AcousticFeatures {
    pub const fn new(
        energy: f32,
        bass: f32,
        mid: f32,
        high: f32,
        centroid: f32,
        flux: f32,
        warmth: f32,
    ) -> Self {
        Self {
            energy,
            bass,
            mid,
            high,
            centroid,
            flux,
            warmth,
        }
    }

    pub fn clamped(self) -> Self {
        Self {
            energy: self.energy.clamp(0.0, 1.0),
            bass: self.bass.clamp(0.0, 1.0),
            mid: self.mid.clamp(0.0, 1.0),
            high: self.high.clamp(0.0, 1.0),
            centroid: self.centroid.clamp(0.0, 1.0),
            flux: self.flux.clamp(0.0, 1.0),
            warmth: self.warmth.clamp(0.0, 1.0),
        }
    }
}

/// Static descriptor for one curated music mood in [`MOOD_CATALOG`].
#[derive(Debug, Clone, Copy)]
pub struct MoodDescriptor {
    pub id: &'static str,
    pub text_key: TextKey,
    pub target: AcousticFeatures,
    pub base_hue: f32,
    pub base_sat: f32,
    pub accent_shift: f32,
    pub flare_shift: f32,
    pub is_monochrome: bool,
}

const fn mood(
    id: &'static str,
    text_key: TextKey,
    energy: f32,
    bass: f32,
    mid: f32,
    high: f32,
    centroid: f32,
    flux: f32,
    warmth: f32,
    base_hue: f32,
    base_sat: f32,
    accent_shift: f32,
    flare_shift: f32,
    is_monochrome: bool,
) -> MoodDescriptor {
    MoodDescriptor {
        id,
        text_key,
        target: AcousticFeatures::new(energy, bass, mid, high, centroid, flux, warmth),
        base_hue,
        base_sat,
        accent_shift,
        flare_shift,
        is_monochrome,
    }
}

/// 100 distinct musical moods spanning the full 360° hue wheel and contrast monochrome.
pub const MOOD_CATALOG: [MoodDescriptor; 100] = [
    // ── Crimson / Red (14): aggressive bass, rock, phonk, industrial ──────────
    mood("crimson_fury", TextKey::MoodCrimsonFury, 0.90, 0.82, 0.44, 0.34, 0.36, 0.88, 0.24, 355.0, 0.86, 22.0, 34.0, false),
    mood("scarlet_pulse", TextKey::MoodScarletPulse, 0.84, 0.72, 0.48, 0.38, 0.44, 0.76, 0.28, 4.0, 0.84, 24.0, 195.0, false),
    mood("ruby_drive", TextKey::MoodRubyDrive, 0.78, 0.68, 0.50, 0.30, 0.40, 0.68, 0.36, 348.0, 0.80, 18.0, 315.0, false),
    mood("blood_moon", TextKey::MoodBloodMoon, 0.60, 0.78, 0.36, 0.16, 0.20, 0.48, 0.48, 358.0, 0.72, -16.0, 22.0, false),
    mood("garnet_rumble", TextKey::MoodGarnetRumble, 0.72, 0.86, 0.32, 0.18, 0.22, 0.62, 0.40, 346.0, 0.74, 26.0, 18.0, false),
    mood("ember_strike", TextKey::MoodEmberStrike, 0.86, 0.74, 0.46, 0.36, 0.42, 0.82, 0.32, 12.0, 0.88, 28.0, -18.0, false),
    mood("magma_core", TextKey::MoodMagmaCore, 0.80, 0.88, 0.30, 0.14, 0.18, 0.70, 0.46, 8.0, 0.82, 24.0, -14.0, false),
    mood("inferno_bass", TextKey::MoodInfernoBass, 0.94, 0.92, 0.28, 0.22, 0.26, 0.92, 0.22, 2.0, 0.90, 20.0, 38.0, false),
    mood("carmine_rush", TextKey::MoodCarmineRush, 0.82, 0.62, 0.54, 0.42, 0.50, 0.78, 0.30, 350.0, 0.82, 30.0, 210.0, false),
    mood("rust_iron", TextKey::MoodRustIron, 0.66, 0.64, 0.52, 0.24, 0.32, 0.56, 0.44, 16.0, 0.68, 22.0, -16.0, false),
    mood("volcanic_ash", TextKey::MoodVolcanicAsh, 0.56, 0.70, 0.38, 0.16, 0.24, 0.42, 0.42, 10.0, 0.56, 18.0, -20.0, false),
    mood("brick_funk", TextKey::MoodBrickFunk, 0.70, 0.58, 0.58, 0.34, 0.46, 0.60, 0.50, 14.0, 0.74, 32.0, 188.0, false),
    mood("velvet_crimson", TextKey::MoodVelvetCrimson, 0.52, 0.56, 0.48, 0.22, 0.30, 0.34, 0.60, 344.0, 0.70, 20.0, 320.0, false),
    mood("dark_rose", TextKey::MoodDarkRose, 0.46, 0.50, 0.46, 0.26, 0.34, 0.28, 0.56, 338.0, 0.64, 24.0, 285.0, false),

    // ── Amber / Gold / Yellow (15): warm funk, pop, soul, acoustic ────────────
    mood("solar_flare", TextKey::MoodSolarFlare, 0.86, 0.46, 0.64, 0.44, 0.56, 0.74, 0.64, 36.0, 0.88, 22.0, 195.0, false),
    mood("golden_hour", TextKey::MoodGoldenHour, 0.60, 0.38, 0.62, 0.34, 0.48, 0.38, 0.78, 42.0, 0.80, -18.0, 28.0, false),
    mood("amber_glow", TextKey::MoodAmberGlow, 0.56, 0.44, 0.58, 0.28, 0.42, 0.34, 0.80, 32.0, 0.78, 22.0, -20.0, false),
    mood("honey_groove", TextKey::MoodHoneyGroove, 0.66, 0.50, 0.62, 0.32, 0.46, 0.50, 0.76, 38.0, 0.80, 18.0, 175.0, false),
    mood("saffron_beat", TextKey::MoodSaffronBeat, 0.74, 0.54, 0.58, 0.36, 0.50, 0.62, 0.68, 28.0, 0.84, 26.0, 188.0, false),
    mood("copper_spark", TextKey::MoodCopperSpark, 0.72, 0.56, 0.56, 0.30, 0.44, 0.58, 0.62, 24.0, 0.76, 20.0, 200.0, false),
    mood("sunburst_pop", TextKey::MoodSunburstPop, 0.82, 0.42, 0.64, 0.48, 0.60, 0.68, 0.66, 48.0, 0.86, -24.0, 192.0, false),
    mood("warm_vinyl", TextKey::MoodWarmVinyl, 0.44, 0.46, 0.56, 0.20, 0.34, 0.26, 0.86, 34.0, 0.62, 24.0, -18.0, false),
    mood("desert_mirage", TextKey::MoodDesertMirage, 0.54, 0.42, 0.54, 0.28, 0.44, 0.32, 0.74, 30.0, 0.66, 26.0, 180.0, false),
    mood("ochre_soul", TextKey::MoodOchreSoul, 0.50, 0.48, 0.60, 0.24, 0.38, 0.30, 0.82, 40.0, 0.64, -18.0, 205.0, false),
    mood("citrine_bounce", TextKey::MoodCitrineBounce, 0.76, 0.38, 0.66, 0.46, 0.58, 0.64, 0.68, 54.0, 0.82, -26.0, 168.0, false),
    mood("bronze_rhythm", TextKey::MoodBronzeRhythm, 0.62, 0.56, 0.54, 0.26, 0.38, 0.48, 0.70, 26.0, 0.70, 28.0, -14.0, false),
    mood("candlelight", TextKey::MoodCandlelight, 0.34, 0.34, 0.52, 0.18, 0.32, 0.18, 0.88, 35.0, 0.60, 16.0, -18.0, false),
    mood("apricot_breeze", TextKey::MoodApricotBreeze, 0.58, 0.34, 0.62, 0.36, 0.52, 0.34, 0.76, 27.0, 0.72, 24.0, 178.0, false),
    mood("topaz_shimmer", TextKey::MoodTopazShimmer, 0.68, 0.36, 0.60, 0.48, 0.62, 0.46, 0.66, 50.0, 0.78, -22.0, 186.0, false),

    // ── Emerald / Jade (14): chill, nature, lo-fi, organic ambient ────────────
    mood("emerald_mist", TextKey::MoodEmeraldMist, 0.40, 0.34, 0.48, 0.26, 0.40, 0.20, 0.80, 145.0, 0.70, 28.0, 195.0, false),
    mood("jade_whisper", TextKey::MoodJadeWhisper, 0.32, 0.28, 0.46, 0.24, 0.38, 0.14, 0.84, 152.0, 0.62, 24.0, -28.0, false),
    mood("moss_garden", TextKey::MoodMossGarden, 0.36, 0.38, 0.48, 0.20, 0.32, 0.18, 0.86, 128.0, 0.64, 30.0, -24.0, false),
    mood("forest_pulse", TextKey::MoodForestPulse, 0.52, 0.46, 0.46, 0.28, 0.42, 0.38, 0.72, 138.0, 0.72, 26.0, -32.0, false),
    mood("mint_drift", TextKey::MoodMintDrift, 0.48, 0.28, 0.50, 0.36, 0.54, 0.26, 0.70, 158.0, 0.68, 28.0, 182.0, false),
    mood("pine_echo", TextKey::MoodPineEcho, 0.38, 0.40, 0.44, 0.22, 0.34, 0.22, 0.78, 132.0, 0.58, 28.0, 210.0, false),
    mood("boreal_calm", TextKey::MoodBorealCalm, 0.28, 0.30, 0.42, 0.26, 0.44, 0.12, 0.82, 160.0, 0.66, 36.0, 135.0, false),
    mood("clover_hop", TextKey::MoodCloverHop, 0.60, 0.40, 0.54, 0.34, 0.50, 0.44, 0.68, 122.0, 0.74, 36.0, -45.0, false),
    mood("sage_harmony", TextKey::MoodSageHarmony, 0.34, 0.32, 0.50, 0.22, 0.36, 0.16, 0.86, 136.0, 0.52, 22.0, -38.0, false),
    mood("viridian_flow", TextKey::MoodViridianFlow, 0.54, 0.36, 0.48, 0.32, 0.48, 0.34, 0.72, 150.0, 0.78, 28.0, 170.0, false),
    mood("meadow_soft", TextKey::MoodMeadowSoft, 0.42, 0.26, 0.56, 0.30, 0.46, 0.20, 0.84, 118.0, 0.62, -40.0, 44.0, false),
    mood("fern_dew", TextKey::MoodFernDew, 0.30, 0.24, 0.46, 0.32, 0.48, 0.16, 0.78, 142.0, 0.60, 32.0, -28.0, false),
    mood("oasis_chill", TextKey::MoodOasisChill, 0.46, 0.38, 0.48, 0.28, 0.44, 0.28, 0.76, 164.0, 0.72, 24.0, -120.0, false),
    mood("matcha_lofi", TextKey::MoodMatchaLofi, 0.44, 0.44, 0.50, 0.18, 0.30, 0.24, 0.88, 124.0, 0.56, 28.0, -68.0, false),

    // ── Teal / Turquoise (13): chillwave, coastal, liquid electronic ──────────
    mood("teal_lagoon", TextKey::MoodTealLagoon, 0.52, 0.42, 0.44, 0.34, 0.52, 0.30, 0.70, 180.0, 0.74, 24.0, 150.0, false),
    mood("turquoise_wave", TextKey::MoodTurquoiseWave, 0.62, 0.38, 0.48, 0.42, 0.60, 0.42, 0.62, 174.0, 0.82, 22.0, 172.0, false),
    mood("aqua_breeze", TextKey::MoodAquaBreeze, 0.48, 0.28, 0.48, 0.44, 0.62, 0.26, 0.64, 186.0, 0.72, -22.0, 160.0, false),
    mood("seafoam_dream", TextKey::MoodSeafoamDream, 0.36, 0.26, 0.46, 0.36, 0.56, 0.18, 0.74, 172.0, 0.60, 26.0, -32.0, false),
    mood("lagoon_drift", TextKey::MoodLagoonDrift, 0.44, 0.36, 0.44, 0.30, 0.48, 0.22, 0.76, 184.0, 0.66, 28.0, -40.0, false),
    mood("glacier_current", TextKey::MoodGlacierCurrent, 0.56, 0.30, 0.42, 0.48, 0.68, 0.34, 0.52, 194.0, 0.76, 24.0, -30.0, false),
    mood("petrol_depth", TextKey::MoodPetrolDepth, 0.50, 0.56, 0.36, 0.24, 0.36, 0.34, 0.62, 190.0, 0.68, -24.0, 168.0, false),
    mood("coral_reef", TextKey::MoodCoralReef, 0.64, 0.36, 0.50, 0.44, 0.58, 0.46, 0.60, 176.0, 0.80, 178.0, -18.0, false),
    mood("cyan_tide", TextKey::MoodCyanTide, 0.68, 0.44, 0.42, 0.46, 0.64, 0.50, 0.54, 192.0, 0.84, 28.0, 154.0, false),
    mood("coastal_haze", TextKey::MoodCoastalHaze, 0.42, 0.30, 0.48, 0.32, 0.50, 0.20, 0.72, 178.0, 0.58, 30.0, -34.0, false),
    mood("verdi_glass", TextKey::MoodVerdiGlass, 0.54, 0.28, 0.50, 0.46, 0.66, 0.32, 0.58, 170.0, 0.70, 32.0, 176.0, false),
    mood("liquid_teal", TextKey::MoodLiquidTeal, 0.66, 0.50, 0.40, 0.40, 0.56, 0.48, 0.60, 182.0, 0.82, -26.0, 146.0, false),
    mood("marine_quiet", TextKey::MoodMarineQuiet, 0.30, 0.36, 0.38, 0.26, 0.44, 0.14, 0.74, 198.0, 0.62, -24.0, 34.0, false),

    // ── Cyan / Cobalt / Indigo (14): synthwave, techno, trance, night drive ───
    mood("neon_cyan", TextKey::MoodNeonCyan, 0.82, 0.48, 0.38, 0.56, 0.76, 0.68, 0.34, 200.0, 0.90, 32.0, 128.0, false),
    mood("electric_sky", TextKey::MoodElectricSky, 0.78, 0.36, 0.46, 0.60, 0.78, 0.62, 0.38, 210.0, 0.88, -22.0, 110.0, false),
    mood("cobalt_drive", TextKey::MoodCobaltDrive, 0.76, 0.54, 0.38, 0.46, 0.66, 0.64, 0.40, 224.0, 0.86, 26.0, -34.0, false),
    mood("sapphire_night", TextKey::MoodSapphireNight, 0.54, 0.48, 0.36, 0.34, 0.50, 0.34, 0.56, 228.0, 0.78, -24.0, 56.0, false),
    mood("azure_synth", TextKey::MoodAzureSynth, 0.72, 0.40, 0.44, 0.54, 0.72, 0.56, 0.44, 214.0, 0.84, 34.0, 116.0, false),
    mood("indigo_rain", TextKey::MoodIndigoRain, 0.44, 0.42, 0.38, 0.32, 0.46, 0.24, 0.66, 240.0, 0.72, -26.0, 48.0, false),
    mood("deep_abyss", TextKey::MoodDeepAbyss, 0.48, 0.64, 0.28, 0.22, 0.30, 0.36, 0.54, 232.0, 0.74, -36.0, 42.0, false),
    mood("ice_velocity", TextKey::MoodIceVelocity, 0.84, 0.32, 0.42, 0.68, 0.86, 0.72, 0.26, 204.0, 0.80, 26.0, -24.0, false),
    mood("midnight_blue", TextKey::MoodMidnightBlue, 0.38, 0.46, 0.34, 0.24, 0.36, 0.18, 0.68, 226.0, 0.68, 28.0, -38.0, false),
    mood("cerulean_air", TextKey::MoodCeruleanAir, 0.50, 0.26, 0.48, 0.50, 0.70, 0.28, 0.58, 208.0, 0.74, 24.0, -28.0, false),
    mood("arctic_pulse", TextKey::MoodArcticPulse, 0.68, 0.40, 0.36, 0.58, 0.80, 0.52, 0.34, 206.0, 0.76, -24.0, 118.0, false),
    mood("starlight_blue", TextKey::MoodStarlightBlue, 0.42, 0.28, 0.42, 0.46, 0.68, 0.22, 0.62, 222.0, 0.70, 36.0, -28.0, false),
    mood("denim_lofi", TextKey::MoodDenimLoFi, 0.40, 0.44, 0.46, 0.24, 0.38, 0.22, 0.72, 218.0, 0.54, -22.0, 38.0, false),
    mood("royal_indigo", TextKey::MoodRoyalIndigo, 0.62, 0.48, 0.42, 0.40, 0.58, 0.46, 0.52, 246.0, 0.80, 34.0, -36.0, false),

    // ── Violet / Magenta / Fuchsia (15): club, dramatic, rave, darkwave ───────
    mood("violet_storm", TextKey::MoodVioletStorm, 0.84, 0.58, 0.44, 0.52, 0.66, 0.78, 0.30, 272.0, 0.86, 38.0, -48.0, false),
    mood("magenta_rave", TextKey::MoodMagentaRave, 0.92, 0.62, 0.46, 0.58, 0.74, 0.90, 0.20, 316.0, 0.92, -32.0, 178.0, false),
    mood("fuchsia_spark", TextKey::MoodFuchsiaSpark, 0.86, 0.52, 0.48, 0.60, 0.76, 0.80, 0.24, 306.0, 0.90, 26.0, -110.0, false),
    mood("orchid_dream", TextKey::MoodOrchidDream, 0.48, 0.34, 0.48, 0.40, 0.58, 0.26, 0.62, 292.0, 0.70, 28.0, -44.0, false),
    mood("amethyst_haze", TextKey::MoodAmethystHaze, 0.54, 0.42, 0.44, 0.38, 0.54, 0.32, 0.58, 278.0, 0.72, 32.0, -38.0, false),
    mood("plum_velvet", TextKey::MoodPlumVelvet, 0.46, 0.50, 0.44, 0.26, 0.40, 0.28, 0.64, 300.0, 0.68, 28.0, -36.0, false),
    mood("ultraviolet", TextKey::MoodUltraviolet, 0.88, 0.54, 0.40, 0.64, 0.82, 0.84, 0.22, 268.0, 0.90, 44.0, -64.0, false),
    mood("laser_pink", TextKey::MoodLaserPink, 0.90, 0.48, 0.50, 0.66, 0.84, 0.86, 0.18, 326.0, 0.92, -30.0, 186.0, false),
    mood("darkwave_pulse", TextKey::MoodDarkwavePulse, 0.74, 0.62, 0.42, 0.40, 0.52, 0.64, 0.36, 286.0, 0.78, 38.0, -56.0, false),
    mood("cosmic_lilac", TextKey::MoodCosmicLilac, 0.58, 0.32, 0.46, 0.52, 0.70, 0.36, 0.50, 274.0, 0.70, 38.0, -52.0, false),
    mood("berry_pop", TextKey::MoodBerryPop, 0.76, 0.46, 0.56, 0.48, 0.64, 0.66, 0.44, 322.0, 0.84, -36.0, 34.0, false),
    mood("royal_purple", TextKey::MoodRoyalPurple, 0.64, 0.52, 0.46, 0.38, 0.54, 0.48, 0.48, 280.0, 0.82, 30.0, 52.0, false),
    mood("iris_twilight", TextKey::MoodIrisTwilight, 0.52, 0.40, 0.46, 0.40, 0.56, 0.30, 0.56, 264.0, 0.68, 34.0, -40.0, false),
    mood("neon_rose", TextKey::MoodNeonRose, 0.80, 0.48, 0.52, 0.54, 0.70, 0.72, 0.32, 332.0, 0.88, -28.0, 196.0, false),
    mood("phantom_mauve", TextKey::MoodPhantomMauve, 0.44, 0.36, 0.48, 0.34, 0.50, 0.24, 0.60, 296.0, 0.58, 26.0, -34.0, false),

    // ── Contrast Monochrome / Silver / Obsidian (15): piano, noir, minimal ────
    mood("noir_piano", TextKey::MoodNoirPiano, 0.24, 0.22, 0.68, 0.14, 0.28, 0.12, 0.92, 220.0, 0.04, 0.0, 0.0, true),
    mood("silver_mist", TextKey::MoodSilverMist, 0.30, 0.18, 0.58, 0.34, 0.58, 0.10, 0.76, 210.0, 0.05, 0.0, 0.0, true),
    mood("obsidian_echo", TextKey::MoodObsidianEcho, 0.22, 0.44, 0.32, 0.10, 0.16, 0.14, 0.70, 230.0, 0.04, 0.0, 0.0, true),
    mood("ivory_keys", TextKey::MoodIvoryKeys, 0.34, 0.16, 0.72, 0.28, 0.46, 0.16, 0.90, 42.0, 0.06, 0.0, 0.0, true),
    mood("graphite_minimal", TextKey::MoodGraphiteMinimal, 0.38, 0.32, 0.56, 0.18, 0.30, 0.24, 0.68, 215.0, 0.03, 0.0, 0.0, true),
    mood("ash_horizon", TextKey::MoodAshHorizon, 0.26, 0.26, 0.50, 0.22, 0.38, 0.10, 0.78, 205.0, 0.04, 0.0, 0.0, true),
    mood("pearl_silence", TextKey::MoodPearlSilence, 0.16, 0.14, 0.54, 0.26, 0.44, 0.06, 0.88, 200.0, 0.03, 0.0, 0.0, true),
    mood("chrome_pulse", TextKey::MoodChromePulse, 0.56, 0.30, 0.54, 0.44, 0.66, 0.44, 0.48, 212.0, 0.06, 0.0, 0.0, true),
    mood("chalk_sketch", TextKey::MoodChalkSketch, 0.28, 0.16, 0.64, 0.30, 0.50, 0.14, 0.82, 38.0, 0.04, 0.0, 0.0, true),
    mood("slate_solitude", TextKey::MoodSlateSolitude, 0.32, 0.34, 0.52, 0.18, 0.32, 0.16, 0.74, 218.0, 0.05, 0.0, 0.0, true),
    mood("smoke_velvet", TextKey::MoodSmokeVelvet, 0.26, 0.38, 0.48, 0.14, 0.24, 0.12, 0.80, 224.0, 0.03, 0.0, 0.0, true),
    mood("platinum_glow", TextKey::MoodPlatinumGlow, 0.42, 0.20, 0.56, 0.48, 0.72, 0.22, 0.66, 206.0, 0.05, 0.0, 0.0, true),
    mood("charcoal_beat", TextKey::MoodCharcoalBeat, 0.50, 0.48, 0.46, 0.16, 0.26, 0.40, 0.58, 220.0, 0.03, 0.0, 0.0, true),
    mood("quartz_air", TextKey::MoodQuartzAir, 0.36, 0.14, 0.60, 0.46, 0.74, 0.18, 0.72, 200.0, 0.04, 0.0, 0.0, true),
    mood("frost_monochrome", TextKey::MoodFrostMonochrome, 0.20, 0.16, 0.48, 0.40, 0.68, 0.08, 0.76, 208.0, 0.05, 0.0, 0.0, true),
];

/// Returns a reference to mood descriptor `idx` (clamped safely to catalog bounds).
pub fn mood_by_index(idx: usize) -> &'static MoodDescriptor {
    &MOOD_CATALOG[idx.min(MOOD_CATALOG.len() - 1)]
}

/// Returns the localized display name of mood `idx` in `locale`.
pub fn mood_display_name(locale: AppLocale, idx: usize) -> &'static str {
    tr(locale, mood_by_index(idx).text_key)
}

/// Weighted 7D Euclidean distance between two acoustic feature vectors.
pub fn mood_feature_distance(a: AcousticFeatures, b: AcousticFeatures) -> f32 {
    let de = (a.energy - b.energy) * 1.15;
    let db = (a.bass - b.bass) * 1.25;
    let dm = (a.mid - b.mid) * 1.00;
    let dh = (a.high - b.high) * 1.15;
    let dc = (a.centroid - b.centroid) * 1.20;
    let df = (a.flux - b.flux) * 1.10;
    let dw = (a.warmth - b.warmth) * 0.95;
    (de * de + db * db + dm * dm + dh * dh + dc * dc + df * df + dw * dw).sqrt()
}

/// Finds the closest mood in [`MOOD_CATALOG`] and returns `(index, similarity_0_to_1)`.
pub fn classify_mood(features: AcousticFeatures) -> (usize, f32) {
    let f = features.clamped();
    let mut best_idx = 0usize;
    let mut best_dist = f32::MAX;
    for (idx, desc) in MOOD_CATALOG.iter().enumerate() {
        let d = mood_feature_distance(f, desc.target);
        if d < best_dist {
            best_dist = d;
            best_idx = idx;
        }
    }
    let similarity = (1.0 - best_dist / 1.8).clamp(0.0, 1.0);
    (best_idx, similarity)
}

/// Synthesizes a full-spectrum or contrast-monochrome 4-color RGBA palette anchored to `mood_idx`.
pub fn compute_full_spectrum_palette(features: AcousticFeatures, mood_idx: usize) -> [[f32; 4]; 4] {
    let f = features.clamped();
    let desc = mood_by_index(mood_idx);

    if desc.is_monochrome {
        // Rich high-contrast noir / obsidian / silver / ivory palette.
        let s = desc.base_sat.clamp(0.0, 0.06);
        let h = desc.base_hue.rem_euclid(360.0);
        let bg_l = 0.035 + f.energy * 0.035;
        let primary_l = 0.34 + f.energy * 0.20 + f.mid * 0.08;
        let crest_l = 0.72 + f.high * 0.16 + f.centroid * 0.06;
        let flare_l = 0.50 + f.flux * 0.22;

        let (r0, g0, b0) = hsl_to_rgb(h, s * 0.8, bg_l.clamp(0.03, 0.10));
        let (r1, g1, b1) = hsl_to_rgb(h, s, primary_l.clamp(0.28, 0.62));
        let (r2, g2, b2) = hsl_to_rgb((h + 8.0) % 360.0, s * 0.5, crest_l.clamp(0.68, 0.94));
        let (r3, g3, b3) = hsl_to_rgb((h + 180.0) % 360.0, s * 0.6, flare_l.clamp(0.42, 0.82));
        return [
            [r0, g0, b0, 1.0],
            [r1, g1, b1, 1.0],
            [r2, g2, b2, 1.0],
            [r3, g3, b3, 1.0],
        ];
    }

    // Gentle continuous hue breathing (±14°) around the mood's spectral family.
    let hue_drift = (f.centroid - desc.target.centroid) * 20.0
        + (desc.target.warmth - f.warmth) * 10.0;
    let base_hue = (desc.base_hue + hue_drift.clamp(-14.0, 14.0)).rem_euclid(360.0);
    let sat = (desc.base_sat + (f.energy - 0.5) * 0.14 + f.flux * 0.08).clamp(0.48, 0.94);
    let bg_sat = (sat * 0.44 + f.bass * 0.10).clamp(0.20, 0.52);

    let (r0, g0, b0) = hsl_to_rgb(base_hue, bg_sat, (0.055 + f.energy * 0.028).clamp(0.045, 0.095));
    let (r1, g1, b1) = hsl_to_rgb(base_hue, sat, (0.44 + f.energy * 0.12).clamp(0.38, 0.60));
    let (r2, g2, b2) = hsl_to_rgb(
        (base_hue + desc.accent_shift).rem_euclid(360.0),
        (sat + 0.06).min(0.95),
        (0.58 + f.high * 0.12).clamp(0.52, 0.76),
    );
    let (r3, g3, b3) = hsl_to_rgb(
        (base_hue + desc.flare_shift).rem_euclid(360.0),
        (sat * 0.96).clamp(0.46, 0.92),
        (0.52 + f.flux * 0.12).clamp(0.46, 0.70),
    );

    [
        [r0, g0, b0, 1.0],
        [r1, g1, b1, 1.0],
        [r2, g2, b2, 1.0],
        [r3, g3, b3, 1.0],
    ]
}

/// Builds a dynamic 4-color RGBA palette centered around a user-selected pair `(color_a, color_b)`.
///
/// Properly handles dark/black and white/silver anchors so presets such as Crimson + Obsidian,
/// Gold + Turquoise, and Ivory + Indigo stay vivid, high-contrast, and reactive to music energy.
pub fn compute_two_color_mood_palette(
    color_a: [f32; 4],
    color_b: [f32; 4],
    features: AcousticFeatures,
) -> [[f32; 4]; 4] {
    let f = features.clamped();
    let (ha, sa, la) = rgb_to_hsl(
        color_a[0].clamp(0.0, 1.0),
        color_a[1].clamp(0.0, 1.0),
        color_a[2].clamp(0.0, 1.0),
    );
    let (hb, sb, lb) = rgb_to_hsl(
        color_b[0].clamp(0.0, 1.0),
        color_b[1].clamp(0.0, 1.0),
        color_b[2].clamp(0.0, 1.0),
    );

    let a_is_dark = la < 0.16;
    let b_is_dark = lb < 0.16;
    let a_is_neutral = sa < 0.12;
    let b_is_neutral = sb < 0.12;

    // Pick the most chromatic anchor for deep background tinting.
    let (bg_h, bg_s) = if !a_is_neutral && (b_is_neutral || sa >= sb) {
        (ha, (sa * 0.36).clamp(0.04, 0.42))
    } else if !b_is_neutral {
        (hb, (sb * 0.36).clamp(0.04, 0.42))
    } else {
        (ha, 0.04)
    };
    let bg_base_l = if a_is_dark || b_is_dark { 0.032 } else { 0.060 };
    let bg_l = (bg_base_l + f.energy * 0.030).clamp(0.025, 0.11);

    // Subtle energy/centroid hue shift around each anchor.
    let shift_a = (f.centroid - 0.5) * 14.0 + (f.bass - 0.4) * -8.0;
    let shift_b = (f.high - 0.4) * 16.0 - (f.warmth - 0.5) * 10.0;

    // Slot 1: primary voice derived from Color A (boosted out of pitch-black if A is dark).
    let (p_h, p_s, p_l) = if a_is_dark && !b_is_dark {
        (
            (hb + shift_b * 0.6).rem_euclid(360.0),
            (sb * (0.90 + f.energy * 0.15)).clamp(0.0, 0.94),
            (0.32 + f.energy * 0.22 + f.bass * 0.08).clamp(0.26, 0.62),
        )
    } else if a_is_dark && b_is_dark {
        (
            ha,
            (sa * 0.6).clamp(0.0, 0.25),
            (0.22 + f.energy * 0.16).clamp(0.18, 0.45),
        )
    } else {
        let s = if a_is_neutral {
            sa
        } else {
            (sa * (0.92 + f.flux * 0.16)).clamp(0.30, 0.95)
        };
        let l = (la * 0.72 + 0.16 + f.energy * 0.14).clamp(0.28, 0.80);
        ((ha + shift_a).rem_euclid(360.0), s, l)
    };

    // Slot 2: luminous crest / highlight blending A & B or brightening the brighter anchor.
    let (c_h, c_s, c_l) = if a_is_neutral && !b_is_neutral {
        // E.g. Ivory + Indigo -> bright crisp ivory/pearl crest.
        (
            (ha + shift_a * 0.3).rem_euclid(360.0),
            (sa * 0.8).clamp(0.0, 0.16),
            (0.76 + f.high * 0.14 + f.energy * 0.05).clamp(0.70, 0.95),
        )
    } else if b_is_neutral && !a_is_neutral {
        let target_l = if b_is_dark {
            (0.58 + f.high * 0.18 + f.energy * 0.10).clamp(0.52, 0.84)
        } else {
            (0.76 + f.high * 0.14).clamp(0.72, 0.95)
        };
        (
            (ha + shift_a + 14.0).rem_euclid(360.0),
            if b_is_dark {
                (sa * 0.88).clamp(0.30, 0.92)
            } else {
                (sa * 0.32).clamp(0.02, 0.28)
            },
            target_l,
        )
    } else {
        let blend_t = (0.45 + f.mid * 0.25 - f.bass * 0.12).clamp(0.15, 0.85);
        let h_mid = lerp_hue(ha, hb, blend_t);
        let s_mid = (sa * (1.0 - blend_t) + sb * blend_t + f.flux * 0.08).clamp(0.0, 0.95);
        let l_mid = (0.58 + f.high * 0.14 + f.energy * 0.08).clamp(0.50, 0.86);
        (h_mid, s_mid, l_mid)
    };

    // Slot 3: accent flare anchored around Color B (or silver/complement if B is pitch-black).
    let (f_h, f_s, f_l) = if b_is_dark && !a_is_dark {
        (
            (ha + 18.0 + shift_a).rem_euclid(360.0),
            (sa * 0.45).clamp(0.06, 0.55),
            (0.46 + f.flux * 0.24 + f.high * 0.10).clamp(0.40, 0.80),
        )
    } else {
        let s = if b_is_neutral {
            sb
        } else {
            (sb * (0.90 + f.high * 0.16)).clamp(0.28, 0.95)
        };
        let l = (lb * 0.72 + 0.18 + f.flux * 0.12).clamp(0.32, 0.88);
        ((hb + shift_b).rem_euclid(360.0), s, l)
    };

    let (r0, g0, b0) = hsl_to_rgb(bg_h, bg_s, bg_l);
    let (r1, g1, b1) = hsl_to_rgb(p_h, p_s, p_l);
    let (r2, g2, b2) = hsl_to_rgb(c_h, c_s, c_l);
    let (r3, g3, b3) = hsl_to_rgb(f_h, f_s, f_l);

    [
        [r0, g0, b0, 1.0],
        [r1, g1, b1, 1.0],
        [r2, g2, b2, 1.0],
        [r3, g3, b3, 1.0],
    ]
}

fn lerp_hue(h1: f32, h2: f32, t: f32) -> f32 {
    let mut diff = (h2 - h1).rem_euclid(360.0);
    if diff > 180.0 {
        diff -= 360.0;
    }
    (h1 + diff * t).rem_euclid(360.0)
}

/// Converts linear-friendly RGB (`0.0..=1.0`) to HSL (`h: 0..360, s: 0..1, l: 0..1`).
pub fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Converts HSL (`h: 0..360, s: 0..1, l: 0..1`) to RGB (`0.0..=1.0`).
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s < 1e-5 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = h.rem_euclid(360.0) / 360.0;
    (
        hue_to_rgb(p, q, hk + 1.0 / 3.0),
        hue_to_rgb(p, q, hk),
        hue_to_rgb(p, q, hk - 1.0 / 3.0),
    )
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_100_unique_moods_with_en_and_ru_translations() {
        assert_eq!(MOOD_CATALOG.len(), 100);
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        for desc in &MOOD_CATALOG {
            assert!(ids.insert(desc.id), "duplicate mood id: {}", desc.id);
            assert!(keys.insert(desc.text_key), "duplicate mood key: {:?}", desc.text_key);
            let en = tr(AppLocale::En, desc.text_key);
            let ru = tr(AppLocale::Ru, desc.text_key);
            assert!(!en.trim().is_empty(), "empty EN mood label for {}", desc.id);
            assert!(!ru.trim().is_empty(), "empty RU mood label for {}", desc.id);
            assert!(desc.base_hue.is_finite() && (0.0..360.0).contains(&desc.base_hue));
            assert!(desc.base_sat.is_finite() && (0.0..=1.0).contains(&desc.base_sat));
        }
    }

    #[test]
    fn classify_mood_covers_diverse_acoustic_profiles_and_full_spectrum() {
        let profiles = [
            // Aggressive bass / phonk -> crimson
            AcousticFeatures::new(0.92, 0.90, 0.30, 0.24, 0.28, 0.90, 0.24),
            // Warm funk / golden pop -> amber/gold
            AcousticFeatures::new(0.62, 0.40, 0.62, 0.34, 0.48, 0.40, 0.80),
            // Chill organic ambient -> emerald
            AcousticFeatures::new(0.38, 0.34, 0.48, 0.24, 0.38, 0.18, 0.82),
            // Liquid coastal -> teal/turquoise
            AcousticFeatures::new(0.56, 0.40, 0.46, 0.40, 0.58, 0.36, 0.66),
            // Bright synthwave -> cyan/cobalt
            AcousticFeatures::new(0.80, 0.46, 0.40, 0.58, 0.76, 0.66, 0.36),
            // Dramatic club rave -> magenta/violet
            AcousticFeatures::new(0.90, 0.60, 0.46, 0.58, 0.74, 0.88, 0.22),
            // Minimalist solo piano -> monochrome
            AcousticFeatures::new(0.24, 0.20, 0.68, 0.16, 0.28, 0.12, 0.92),
        ];

        let mut selected = HashSet::new();
        let mut saw_red = false;
        let mut saw_gold = false;
        let mut saw_green_teal = false;
        let mut saw_blue = false;
        let mut saw_magenta = false;
        let mut saw_mono = false;

        for f in profiles {
            let (idx, sim) = classify_mood(f);
            assert!(sim > 0.5, "expected good match similarity, got {sim}");
            selected.insert(idx);
            let desc = mood_by_index(idx);
            let pal = compute_full_spectrum_palette(f, idx);
            for col in &pal {
                for &ch in col {
                    assert!(ch.is_finite() && (0.0..=1.0).contains(&ch));
                }
                assert_eq!(col[3], 1.0);
            }
            let (h, s, _) = rgb_to_hsl(pal[1][0], pal[1][1], pal[1][2]);
            if desc.is_monochrome {
                assert!(s <= 0.10, "monochrome primary must stay low-sat, got {s}");
                saw_mono = true;
            } else if !(30.0..=335.0).contains(&h) {
                saw_red = true;
            } else if (20.0..=68.0).contains(&h) {
                saw_gold = true;
            } else if (110.0..=198.0).contains(&h) {
                saw_green_teal = true;
            } else if (198.0..260.0).contains(&h) {
                saw_blue = true;
            } else if (260.0..=340.0).contains(&h) {
                saw_magenta = true;
            }
        }

        assert_eq!(selected.len(), 7, "all 7 profiles must resolve to distinct moods");
        assert!(saw_red && saw_gold && saw_green_teal && saw_blue && saw_magenta && saw_mono);
    }

    #[test]
    fn two_color_preset_palette_generates_valid_dynamic_colors() {
        let pairs = [
            ([0.90, 0.12, 0.18, 1.0], [0.04, 0.04, 0.05, 1.0]), // Crimson + Obsidian
            ([0.96, 0.72, 0.16, 1.0], [0.08, 0.80, 0.78, 1.0]), // Gold + Turquoise
            ([0.94, 0.94, 0.97, 1.0], [0.22, 0.24, 0.78, 1.0]), // Ivory + Indigo
        ];
        let low = AcousticFeatures::new(0.22, 0.25, 0.45, 0.20, 0.30, 0.15, 0.75);
        let high = AcousticFeatures::new(0.92, 0.80, 0.55, 0.80, 0.85, 0.88, 0.25);

        for (ca, cb) in pairs {
            let p_low = compute_two_color_mood_palette(ca, cb, low);
            let p_high = compute_two_color_mood_palette(ca, cb, high);

            for pal in [p_low, p_high] {
                for col in &pal {
                    for &ch in col {
                        assert!(ch.is_finite() && (0.0..=1.0).contains(&ch));
                    }
                    assert_eq!(col[3], 1.0);
                }
                let (_, _, bg_l) = rgb_to_hsl(pal[0][0], pal[0][1], pal[0][2]);
                assert!(bg_l < 0.15, "background stop must remain dark, got l={bg_l}");
            }

            let shift: f32 = p_low
                .iter()
                .zip(p_high.iter())
                .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs()))
                .sum();
            assert!(
                shift > 0.25,
                "expected 2-color palette to evolve dynamically with music energy (shift={shift})"
            );
        }
    }
}
