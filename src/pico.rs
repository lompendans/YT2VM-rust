//! Raspberry Pi Pico HID bridge over a serial port. Port of list_serial_ports, PicoController
//! and the ChatPlaysApp pico_* methods (the UI passes in what the Qt widgets held).

use crate::app::App;
use std::io::Write;
use std::time::Duration;

pub fn list_serial_ports() -> Vec<String> {
    let mut ports: Vec<String> = serialport::available_ports().map(|v| v.into_iter().map(|p| p.port_name).collect()).unwrap_or_default();
    if ports.is_empty() {
        ports = if cfg!(windows) {
            (3..12).map(|i| format!("COM{i}")).collect()
        } else {
            vec!["/dev/ttyACM0".into(), "/dev/ttyACM1".into(), "/dev/ttyUSB0".into()]
        };
    }
    ports
}

pub struct PicoController {
    pub port: String,
    pub baud: u32,
    pub ser: Option<Box<dyn serialport::SerialPort>>,
    pub status: String,
}

impl PicoController {
    pub fn new(port: &str, baud: u32) -> Self {
        PicoController { port: port.into(), baud, ser: None, status: "not connected".into() }
    }

    pub fn connect(&mut self) -> bool {
        self.ser = None;
        match serialport::new(&self.port, self.baud).timeout(Duration::from_secs(1)).open() {
            Ok(s) => {
                self.ser = Some(s);
                self.status = format!("connected on {}", self.port);
                true
            }
            Err(e) => {
                self.ser = None;
                self.status = format!("connect failed: {e}");
                false
            }
        }
    }

    pub fn close(&mut self) {
        self.ser = None;
        self.status = "not connected".into();
    }

    pub fn send_line(&mut self, line: &str) {
        let Some(s) = self.ser.as_mut() else { return };
        if let Err(e) = s.write_all(format!("{line}\n").as_bytes()) {
            self.status = format!("write error: {e}");
        }
    }

    /// Chat command -> Pico line ("TYPE hello", "CLICK", ...). None when the Pico has no such command.
    pub fn line_for(cmd: &str, arg: &str) -> Option<String> {
        let base = cmd.strip_prefix('!').unwrap_or(cmd).to_lowercase();
        let verb = match base.as_str() {
            "type" => "TYPE",
            "send" => "SEND",
            "key" => "KEY",
            "combo" => "COMBO",
            "keydown" => "KEYDOWN",
            "keyup" => "KEYUP",
            "click" | "lclick" => "CLICK",
            "rclick" => "RCLICK",
            "mclick" => "MCLICK",
            "move" => "MOVE",
            "abs" => "ABS",
            "scroll" => "SCROLL",
            "drag" => "DRAG",
            _ => return None,
        };
        Some(format!("{verb} {arg}").trim().to_string())
    }

    pub fn dispatch(&mut self, cmd: &str, arg: &str) {
        if let Some(l) = Self::line_for(cmd, arg) {
            self.send_line(&l);
        }
    }
}

impl App {
    pub fn pico_connected(&self) -> bool {
        self.pico.lock().as_ref().map(|p| p.ser.is_some()).unwrap_or(false)
    }

    pub fn pico_dispatch(&self, cmd: &str, arg: &str) -> Result<(), String> {
        let mut g = self.pico.lock();
        let p = g.as_mut().ok_or("no pico")?;
        p.dispatch(cmd, arg);
        if p.status.starts_with("write error") {
            return Err(p.status.clone());
        }
        Ok(())
    }

    /// _apply_pico_target (target from the UI combo).
    pub fn apply_pico_target(&self, target: &str) {
        let conn = self.pico_connected();
        {
            let mut st = self.st.lock();
            st.pico_target = target.into();
            st.pico_enabled = (target == "pico" || target == "both") && conn;
        }
        self.cfg.write().set("pico_target", target);
        self.save_settings();
    }

    /// pico_connect: returns (ok, status text) for the status label.
    pub fn pico_connect(&self, port: &str, target: &str) -> (bool, String) {
        self.cfg.write().set("pico_port", port.trim());
        self.save_settings();
        let mut p = PicoController::new(port.trim(), 115200);
        let ok = p.connect();
        let status = p.status.clone();
        *self.pico.lock() = Some(p);
        let mut st = self.st.lock();
        st.pico_target = target.into();
        st.pico_enabled = ok && (target == "pico" || target == "both");
        (ok, status)
    }

    pub fn pico_disconnect(&self) {
        if let Some(p) = self.pico.lock().as_mut() {
            p.close();
        }
        self.st.lock().pico_enabled = false;
    }

    /// pico_test: false means "connect first".
    pub fn pico_test(&self) -> bool {
        let sent = match self.pico.lock().as_mut() {
            Some(p) if p.ser.is_some() => {
                p.send_line("TYPE hi");
                true
            }
            _ => false,
        };
        if sent {
            self.log("[system]", "sent test 'hi' to Pico.", "sysmsg");
        }
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        assert_eq!(PicoController::line_for("!type", "hi").as_deref(), Some("TYPE hi"));
        assert_eq!(PicoController::line_for("LCLICK", "").as_deref(), Some("CLICK"));
        assert_eq!(PicoController::line_for("!revert", ""), None);
        assert!(!list_serial_ports().is_empty());
    }
}
