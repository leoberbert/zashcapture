//! Output destinations: everything that happens to a finished capture after it was taken.

use crate::fx;
use crate::img::{self, Format, Shot};
use crate::settings::{self, Dest, Settings};
use crate::win;
use std::path::PathBuf;

/// Expand `%MYDOCUMENTS%`, `%MYDESKTOP%`, `%COMPUTERNAME%` and `%USERNAME%` (reference "Auto Save" tips).
pub fn expand_vars(s: &str) -> String {
    #[cfg(windows)]
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    #[cfg(not(windows))]
    let (user, computer) = (
        std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default(),
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|h| h.trim().to_string()))
            .unwrap_or_default(),
    );
    #[cfg(windows)]
    let (user, computer) = (env("USERNAME"), env("COMPUTERNAME"));
    s.replace(
        "%MYDOCUMENTS%",
        &win::user_folder("Documents").to_string_lossy(),
    )
    .replace(
        "%MYDESKTOP%",
        &win::user_folder("Desktop").to_string_lossy(),
    )
    .replace("%COMPUTERNAME%", &computer)
    .replace("%USERNAME%", &user)
}

/// Border and automatic edge effect, applied to every capture before it is delivered.
pub fn prepare(mut shot: Shot, s: &Settings) -> Shot {
    if s.border_px > 0 {
        shot = shot.with_border(s.border_px, [25, 32, 48, 255]);
    }
    if s.auto_edge {
        shot = match s.auto_edge_kind {
            0 => fx::drop_shadow(&shot, 6, 8, [0, 0, 0], 160, [255, 255, 255, 0]),
            1 => fx::add_frame(&shot, 6, [40, 40, 40], fx::FrameStyle::Bevel),
            2 => fx::torn_edge(&shot, 10, 7, fx::Sides::ALL),
            _ => fx::fade_edge(&shot, 24, fx::Sides::ALL),
        };
    }
    shot
}

/// Colour-depth conversion (24-bit keeps the picture untouched).
pub fn apply_color_mode(shot: &Shot, colors: u16, gray: bool) -> Shot {
    use fx::ColorDepth::*;
    let depth = match (colors, gray) {
        (256, true) => Some(Gray256),
        (16, true) => Some(Gray16),
        (256, false) => Some(Colors256),
        (16, false) => Some(Colors16),
        (2, _) => Some(Colors2),
        _ => None,
    };
    match depth {
        Some(d) => fx::reduce_colors(shot, d, false),
        None if gray => fx::grayscale(shot, None),
        None => shot.clone(),
    }
}

/// File name without extension for the next capture, following the "File name template" setting.
pub fn file_stem(s: &Settings, sequence: u32) -> String {
    let time = win::local_time_fields();
    if s.file_template.is_empty() {
        return format!(
            "{}-{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            s.file_prefix, time[0], time[1], time[2], time[3], time[4], time[5]
        );
    }
    settings::template_name(&expand_vars(&s.file_template), time, sequence)
        .unwrap_or_else(|_| format!("Captura-{sequence}"))
}

/// Save to the output folder without asking. Returns the written path.
pub fn auto_save(shot: &Shot, s: &Settings) -> Result<PathBuf, String> {
    let shot = apply_color_mode(shot, s.autosave_colors, s.autosave_gray);
    let bytes = img::encode(&shot, s.format, s.jpeg_quality)?;
    let dir = expand_vars(&s.save_dir);
    let path = if s.file_template.is_empty() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string();
        settings::write_unique(
            settings::unique_path(&dir, &s.file_prefix, s.format.ext(), &stamp),
            &bytes,
        )?
    } else {
        settings::write_template(
            &dir,
            &expand_vars(&s.file_template),
            s.format.ext(),
            win::local_time_fields(),
            &bytes,
        )?
    };
    if s.open_output_folder {
        win::open_with_shell("open", &dir);
    }
    if s.open_external && !s.external_program.trim().is_empty() {
        let _ = std::process::Command::new(s.external_program.trim())
            .arg(&path)
            .spawn();
    }
    Ok(path)
}

/// The user's answer to a Save or printer chooser.
pub enum Pick {
    Path(PathBuf),
    Printer(String),
}

/// Default file name and folder offered by the Save dialog.
pub fn save_defaults(s: &Settings) -> (String, PathBuf) {
    (
        format!("{}.{}", file_stem(s, 1), s.format.ext()),
        PathBuf::from(expand_vars(&s.save_dir)),
    )
}

/// True when `dest` must ask the user first: the Save dialog, or the printer list unless printing directly.
pub fn needs_pick(dest: Dest, s: &Settings) -> bool {
    match dest {
        Dest::FileDialog => true,
        Dest::Printer => !s.print_direct,
        _ => false,
    }
}

/// Deliver to a non-editor destination. `pick` answers `needs_pick`. Returns the message to show.
pub fn deliver(
    dest: Dest,
    shot: &Shot,
    s: &Settings,
    pick: Option<Pick>,
) -> Result<String, String> {
    match dest {
        Dest::Editor => Err("O editor é aberto pela interface".into()),
        Dest::Clipboard => {
            let shot = if s.convert_256_colors {
                apply_color_mode(shot, 256, false)
            } else {
                shot.clone()
            };
            win::clipboard_set_image(&shot).map(|_| "Captura copiada".into())
        }
        Dest::File => {
            let p = auto_save(shot, s)?;
            Ok(format!("Salvo em {}", p.display()))
        }
        Dest::FileDialog => {
            let Some(Pick::Path(path)) = pick else {
                return Err("Salvamento cancelado".into());
            };
            let fmt = path
                .extension()
                .and_then(|e| e.to_str())
                .and_then(Format::from_ext)
                .unwrap_or(s.format);
            let bytes = img::encode(shot, fmt, s.jpeg_quality)?;
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            Ok(format!("Salvo em {}", path.display()))
        }
        Dest::Printer => {
            let printer = match pick {
                Some(Pick::Printer(name)) => name,
                _ => win::default_printer()
                    .ok_or_else(|| "Nenhuma impressora padrão configurada".to_string())?,
            };
            win::print_shot(shot, &printer)?;
            Ok("Enviado para a impressora".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_documented_variables() {
        std::env::set_var("USERNAME", "ana");
        let s = expand_vars("%MYDOCUMENTS%/Cap-%USERNAME%");
        let docs = win::user_folder("Documents");
        assert_eq!(s, format!("{}/Cap-ana", docs.display()));
        assert!(!expand_vars("%MYDESKTOP%").contains('%'));
    }

    #[test]
    fn color_modes_limit_palette() {
        let mut img = Shot::filled(64, 64, [0, 0, 0, 255]);
        for y in 0..64 {
            for x in 0..64 {
                img.set(
                    x,
                    y,
                    [(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, 255],
                );
            }
        }
        assert!(fx::count_colors(&apply_color_mode(&img, 16, false)) <= 16);
        assert!(fx::count_colors(&apply_color_mode(&img, 2, false)) <= 2);
        let g = apply_color_mode(&img, 24, true);
        let p = g.px(10, 20);
        assert!(p[0] == p[1] && p[1] == p[2]);
        assert_eq!(apply_color_mode(&img, 24, false).rgba, img.rgba);
    }

    #[test]
    fn file_stem_follows_template() {
        let mut s = Settings::default();
        s.file_template = "Shot#####".into();
        assert_eq!(file_stem(&s, 32), "Shot00032");
    }
}
