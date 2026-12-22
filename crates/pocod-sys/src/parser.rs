/// Parses battery temperature (Celsius) from `dumpsys battery` output.
/// Android reports tenths of a degree Celsius (e.g., `temperature: 385` -> `38.5`).
pub fn parse_battery_temp_c(output: &str) -> Option<f32> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("temperature:") {
            if let Ok(raw) = rest.trim().parse::<i32>() {
                return Some(raw as f32 / 10.0);
            }
        }
    }
    None
}

/// Parses screen on/off state from `dumpsys power` or `dumpsys window displays`.
pub fn parse_screen_on(output: &str) -> Option<bool> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("mWakefulness=") {
            let val = rest.trim();
            return Some(val.eq_ignore_ascii_case("Awake"));
        }
        if let Some(rest) = trimmed.strip_prefix("Display Power: state=") {
            let val = rest.trim();
            return Some(val.eq_ignore_ascii_case("ON"));
        }
        if let Some(rest) = trimmed.strip_prefix("mScreenOnFully=") {
            return match rest.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
    }
    None
}

/// Parses foreground package name from `dumpsys activity activities` output.
/// Supports common Android/HyperOS formats: `topResumedActivity`, `mResumedActivity`, `ResumedActivity`.
pub fn parse_foreground_package(output: &str) -> Option<String> {
    for key in [
        "topResumedActivity=",
        "mResumedActivity:",
        "ResumedActivity:",
    ] {
        for line in output.lines() {
            let trimmed = line.trim();
            if let Some(idx) = trimmed.find(key) {
                let after = &trimmed[idx + key.len()..];
                if let Some(pkg) = extract_component_package(after) {
                    return Some(pkg);
                }
            }
        }
    }
    None
}

fn extract_component_package(fragment: &str) -> Option<String> {
    for token in fragment.split_whitespace() {
        if let Some((pkg, _activity)) = token.split_once('/') {
            let clean = pkg.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '_');
            if clean.contains('.') && !clean.starts_with('.') {
                return Some(clean.to_string());
            }
        }
    }
    None
}

/// Parses `pm list packages` lines of the form `package:com.example.app`.
pub fn parse_package_list(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:").map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_battery_temp() {
        let sample = "
Current Battery Service state:
  AC powered: false
  temperature: 392
  voltage: 4120
";
        assert_eq!(parse_battery_temp_c(sample), Some(39.2));
    }

    #[test]
    fn parses_screen_state() {
        assert_eq!(parse_screen_on("  mWakefulness=Awake\n"), Some(true));
        assert_eq!(parse_screen_on("  mWakefulness=Asleep\n"), Some(false));
        assert_eq!(parse_screen_on("Display Power: state=ON"), Some(true));
        assert_eq!(parse_screen_on("Display Power: state=OFF"), Some(false));
    }

    #[test]
    fn parses_foreground_package_hyperos_formats() {
        let sample1 = "    topResumedActivity=ActivityRecord{a1b2c3 u0 com.whatsapp/.HomeActivity t42}";
        assert_eq!(
            parse_foreground_package(sample1).as_deref(),
            Some("com.whatsapp")
        );

        let sample2 = "  mResumedActivity: ActivityRecord{9f8e7d u0 com.miui.home/.launcher.Launcher t1}";
        assert_eq!(
            parse_foreground_package(sample2).as_deref(),
            Some("com.miui.home")
        );

        let sample3 = "    ResumedActivity: ActivityRecord{123 u0 com.instagram.android/com.instagram.mainactivity.InstagramMainActivity t88}";
        assert_eq!(
            parse_foreground_package(sample3).as_deref(),
            Some("com.instagram.android")
        );
    }

    #[test]
    fn parses_pm_package_list() {
        let sample = "package:com.miui.msa.global\npackage:com.miui.analytics\n";
        assert_eq!(
            parse_package_list(sample),
            vec!["com.miui.msa.global", "com.miui.analytics"]
        );
    }
}
