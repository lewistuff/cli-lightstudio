//! Command-line interface definition.

use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "litra-studio",
    version,
    about = "Control a Logitech Litra light and make it follow your webcam",
    long_about = "Control a Logitech Litra light (Glow / Beam) from the command line, \
and automatically turn it on when your webcam starts a call or session."
)]
pub struct Cli {
    /// Target a specific light by serial number (only needed if several are connected)
    #[arg(long, global = true)]
    pub serial: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Turn the light on
    On,
    /// Turn the light off
    Off,
    /// Toggle the light on/off
    Toggle,
    /// Set brightness as a percentage (0-100), or raw lumens with --lumen
    Brightness {
        /// Brightness value: 0-100 by default, or lumens if --lumen is given
        value: u16,
        /// Interpret VALUE as raw lumens instead of a percentage
        #[arg(long)]
        lumen: bool,
    },
    /// Set color temperature in Kelvin (typically 2700-6500)
    #[command(alias = "temp")]
    Temperature {
        /// Color temperature in Kelvin
        kelvin: u16,
    },
    /// Show the light's current state
    Status,
    /// List connected Litra lights and cameras
    Devices,
    /// Watch the webcam and make the light follow it (runs in the foreground)
    Watch(WatchArgs),
    /// Manage the background login agent that runs `watch` automatically
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Args, Clone)]
pub struct WatchArgs {
    /// Only react to a camera whose name contains this text (e.g. "acer")
    #[arg(long)]
    pub camera: Option<String>,
    /// Brightness percentage (0-100) to set when the light turns on
    #[arg(long)]
    pub brightness: Option<u16>,
    /// Color temperature in Kelvin to set when the light turns on
    #[arg(long)]
    pub temperature: Option<u16>,
    /// Accepted for compatibility; `watch` is event-driven and ignores this flag
    #[arg(long)]
    #[allow(dead_code)]
    pub interval: Option<u64>,
    /// Leave the light untouched when the camera turns off (don't auto-off)
    #[arg(long)]
    pub no_off: bool,
}

#[derive(Subcommand, Clone)]
pub enum ServiceAction {
    /// Install and start the login agent (runs `watch` in the background at login)
    Install(WatchArgs),
    /// Stop and remove the login agent
    Uninstall,
    /// Show whether the agent is installed and running
    Status,
}
