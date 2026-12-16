//! Where Zephyr comes from.

pub const ZEPHYR_REMOTE: &str = "zephyrproject-rtos";
pub const ZEPHYR_URL_BASE: &str = "https://github.com/zephyrproject-rtos";

pub fn zephyr_url() -> String {
    format!("{ZEPHYR_URL_BASE}/zephyr")
}
