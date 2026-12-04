//! The user guide window (yt2vm.py show_welcome_guide): chapters on the left, the text on the right.

use eframe::egui;
use egui::RichText;

pub const GUIDE_FLAG: &str = "guide_seen.flag";

pub const CHAPTERS: &[(&str, &[(&str, &str)])] = &[
    ("Getting Started", &[
        ("h1", "Getting Started"),
        ("body", "Welcome to {app}. Your chat drives a virtual machine live on stream."),
        ("h2", "First-time setup"),
        ("body", "1.  Paste your YouTube stream link or channel into the Dashboard."),
        ("body", "    A full URL, a bare video ID, or an @channel all work."),
        ("code", "  youtube.com/watch?v=abc123XYZ    or    @yourchannel"),
        ("body", "2.  Pick your VM on the VM Config page (press Refresh if the list is empty)."),
        ("body", "3.  Press  Connect Chat  on the Dashboard."),
        ("h2", "Quick Actions"),
        ("body", "The Dashboard has Start VM, Stop VM, Restart VM, Toggle Chat and Revert Snapshot."),
        ("h2", "24/7 mode"),
        ("body", "Settings -> 'Auto-start VM on launch'. If the VM crashes or powers off, the watchdog brings it back automatically."),
        ("tip", "Tip: press Ctrl+K anywhere to search every page and action."),
    ]),
    ("Chat Commands", &[
        ("h1", "Chat Commands"),
        ("body", "Viewers type these in your live chat. Every command starts with your prefix (default '!')."),
        ("h2", "Keyboard"),
        ("code", "  !type hello          types 'hello' into the VM"),
        ("code", "  !send notepad        types text, then presses Enter"),
        ("code", "  !key enter           presses one key"),
        ("code", "  !combo win+r         presses Win and R together"),
        ("code", "  !keydown shift       holds a key"),
        ("code", "  !keyup shift         releases a held key"),
        ("h2", "Mouse"),
        ("code", "  !click / !rclick / !mclick     mouse buttons"),
        ("code", "  !move right 60                 move the cursor"),
        ("code", "  !abs 500 300                   jump to x=500 y=300"),
        ("code", "  !scroll 3                      scroll (negative = down)"),
        ("code", "  !drag 100 200                  click and drag"),
        ("h2", "Chaining"),
        ("body", "Several commands can go in ONE message, separated by spaces:"),
        ("code", "  !combo win+r !wait 1 !send notepad"),
        ("tip", "Tip: pipes work too, but they are optional - spaces are enough."),
        ("h2", "Votes"),
        ("code", "  !revert / !restartvm      viewers vote, mods act instantly"),
        ("code", "  !skipsong !pausesong      music votes"),
        ("code", "  !changevm <os>            vote for the next OS (if enabled)"),
    ]),
    ("Mod Commands", &[
        ("h1", "Mod Commands"),
        ("body", "Only moderators and the stream owner can run these."),
        ("h2", "Moderation"),
        ("code", "  !ban <user>              block a user from commands"),
        ("code", "  !unban <user>            lift a ban"),
        ("code", "  !timeout <user> <mins>   temporary ban"),
        ("code", "  !whois <user>            ban status and strike count"),
        ("code", "  !strikes <user>          clear their strikes"),
        ("code", "  !slowmode <sec>          set the viewer cooldown"),
        ("code", "  !sendfile + attachment   Discord admins/owner: file to the VM desktop"),
        ("code", "  !lockdown / !unlock      mods-only chat toggle"),
        ("h2", "Stream"),
        ("code", "  !flash <msg>             flash a message on the overlays"),
        ("code", "  !shout / !alert / !pin   styled overlay flashes"),
        ("code", "  !scene <name>            switch OBS scene"),
        ("code", "  !announce <msg>          announcement in chat"),
        ("h2", "System"),
        ("code", "  !vmstatus / !stats       quick status"),
        ("code", "  !snapshotnow             take a snapshot"),
        ("code", "  !revertnow / !restartnow instant VM actions"),
        ("code", "  !purge                   clear the command queue"),
        ("code", "  !kill / !rebuild         kill VM procs / rebuild COM"),
        ("code", "  !closedialog             close VirtualBox crash popups"),
        ("code", "  !allowshell              toggle viewer !cmd/!run access"),
    ]),
    ("VMs and Backends", &[
        ("h1", "VMs and Backends"),
        ("body", "The VMS page picks which virtualization backend drives the guest."),
        ("h2", "VirtualBox (default)"),
        ("body", "Input goes through VirtualBox's native COM interface, which always matches your installed version. Keyboard and mouse both work."),
        ("h2", "VMware Workstation"),
        ("body", "1.  Set the path to vmrun (auto-detected on most systems)."),
        ("body", "2.  Pick your .vmx - the VMS page scans Documents/Virtual Machines automatically."),
        ("body", "3.  If your VMs live elsewhere, use 'This is not my VM folder' to browse."),
        ("body", "4.  With the VM powered OFF, press 'Enable VNC in .vmx'."),
        ("body", "5.  Press 'Switch to VMware'."),
        ("code", "  pip install vncdotool        required for VMware input"),
        ("tip", "Tip: vmrun cannot inject keystrokes, so VMware input runs over VNC."),
        ("tip", "Tip: set keymap 'dk' or 'us' to match your guest's keyboard."),
        ("h2", "Snapshots"),
        ("body", "The Snapshots page lists, creates, restores and deletes snapshots for the active VM."),
    ]),
    ("Overlays and OBS", &[
        ("h1", "Overlays and OBS"),
        ("body", "Add these as Browser Sources in OBS. The Overlays page can copy each URL."),
        ("code", "  /obsnew        liquid glass chat"),
        ("code", "  /oldobsnew     classic dark chat"),
        ("code", "  /stats         uptime, viewers, likes, commands"),
        ("code", "  /ultradebug    queue, COM state, threads"),
        ("h2", "OBS connection"),
        ("body", "Set host, port and password on the OBS page, then use the scene buttons to test."),
        ("h2", "Flash messages"),
        ("body", "Type into the Flash box on the OBS or Chat Tools page, and it appears on every overlay at once."),
        ("tip", "Tip: overlays bind to localhost by default. Set YT2VM_LAN=1 to expose them to your network."),
    ]),
    ("Safety and Recovery", &[
        ("h1", "Safety and Recovery"),
        ("body", "The bot protects both the guest and the stream automatically."),
        ("h2", "Viewer protection"),
        ("body", "Destructive payloads are blocked even when obfuscated - 'shutdown', 'sh-u.t_d0wn' and '$hutd0wn' are all caught. IP-grabber links are blocked too."),
        ("body", "Shell commands (!cmd, !run) are mod-only unless you enable them."),
        ("body", "Per-user cooldown and spam limits apply, with an auto timeout after repeat strikes."),
        ("h2", "Auto-recovery"),
        ("body", "A watchdog escalates through refresh, rebuild, kill+restart, revert, then relaunch, with cooldowns so it never thrashes."),
        ("body", "VirtualBox crash dialogs are detected, OK is clicked, and the process is force-killed if it will not close."),
        ("tip", "Tip: turn this off with auto_recover in settings if you prefer manual control."),
    ]),
    ("Tools", &[
        ("h1", "Tools"),
        ("body", "Extras that make long streams easier."),
        ("h2", "Automation"),
        ("body", "Run any command on a timer - keep-alive keys, periodic announcements, scheduled reverts."),
        ("h2", "Replay"),
        ("body", "Records chat with real timestamps and replays it preserving the ORIGINAL gaps between messages. Commands are shown, never re-executed."),
        ("tip", "Tip: five quick clicks on the status label starts a replay instantly."),
        ("h2", "Quick Type and Macros"),
        ("body", "Type whole blocks into the VM, save reusable snippets, and launch Windows apps in one click."),
        ("h2", "Appearance"),
        ("body", "Eight themes and nine accent colours, plus text size and motion settings."),
        ("h2", "Backup"),
        ("body", "Export chat logs, back up your config, and save the snapshot list."),
    ]),
];

/// Open state: (chapter, "don't show again").
pub struct Guide {
    pub chapter: usize,
    pub dont: bool,
}

impl Guide {
    pub fn new() -> Guide {
        Guide { chapter: 0, dont: std::path::Path::new(GUIDE_FLAG).exists() }
    }
}

/// Draw the guide. Returns false once it was closed (the preference is saved then).
pub fn show(ctx: &egui::Context, t: &super::theme::Tokens, g: &mut Guide, app_name: &str) -> bool {
    let mut open = true;
    let mut close = false;
    egui::Window::new(format!("{app_name} - User Guide"))
        .open(&mut open)
        .collapsible(false)
        .default_size(egui::vec2(940.0, 640.0))
        .show(ctx, |ui| {
            // band
            egui::Frame::new().fill(t.get("accent_tint")).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(18, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("{app_name} user guide")).size(19.0).strong().color(t.get("hi")));
                        ui.label(RichText::new("Everything you need to run a chat-plays stream").color(t.get("muted")));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        super::widgets::pill(ui, t, &format!("v{}", crate::paths::VERSION), "accent");
                    });
                });
            });
            ui.add_space(10.0);
            // a fixed-height row: the separator would otherwise stretch to the full screen height
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 400.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(220.0);
                    for (i, (title, _)) in CHAPTERS.iter().enumerate() {
                        if ui.selectable_label(g.chapter == i, *title).clicked() {
                            g.chapter = i;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("guide", g.chapter)).max_height(400.0).auto_shrink([false, false]).show(ui, |ui| ui.vertical(|ui| {
                    for (tag, c) in CHAPTERS[g.chapter].1 {
                        let c = c.replace("{app}", app_name);
                        match *tag {
                            "h1" => {
                                ui.label(RichText::new(c).size(24.0).strong().color(t.get("hi")));
                                ui.add_space(6.0);
                            }
                            "h2" => {
                                ui.add_space(12.0);
                                ui.label(RichText::new(c).size(16.0).strong().color(t.get("accent_text")));
                            }
                            "code" => {
                                egui::Frame::new().fill(t.get("input")).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(c).monospace().color(t.get("ok_soft")));
                                });
                            }
                            "tip" => {
                                ui.add_space(4.0);
                                ui.label(RichText::new(c).italics().color(t.get("muted")));
                            }
                            _ => {
                                ui.label(RichText::new(c).color(t.get("text")));
                            }
                        }
                    }
                }));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                super::widgets::toggle(ui, t, &mut g.dont, "Don't show this guide on startup");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if super::widgets::button(ui, t, "Got it, close guide", "primary").clicked() {
                        close = true;
                    }
                });
            });
        });
    if !open || close {
        // save_pref
        let r = if g.dont { std::fs::write(GUIDE_FLAG, "seen") } else if std::path::Path::new(GUIDE_FLAG).exists() { std::fs::remove_file(GUIDE_FLAG) } else { Ok(()) };
        if let Err(e) = r {
            crate::logging::plog("UI", format!("guide preference not saved: {e}"));
        }
        return false;
    }
    true
}
