//! Startup geometry only. Showing an existing window must preserve the user's size and position.
use tauri::{Manager, PhysicalPosition, PhysicalSize};

/// Calculate the outer frame in physical pixels. The caps are logical pixels, independent of DPI.
fn frame(screen: PhysicalSize<u32>, work: PhysicalSize<u32>, scale: f64) -> PhysicalSize<u32> {
    let axis = |span: u32, available: u32, cap: f64| {
        ((f64::from(span) * 0.8).min(cap * scale).round() as u32).min(available)
    };
    PhysicalSize::new(
        axis(screen.width, work.width, 1600.),
        axis(screen.height, work.height, 1000.),
    )
}

fn fit(window: &tauri::Window) -> tauri::Result<()> {
    let Some(monitor) = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
    else {
        return Ok(());
    };
    let work = monitor.work_area();
    let target = frame(*monitor.size(), work.size, monitor.scale_factor());
    if target.width == 0 || target.height == 0 {
        return Ok(());
    }
    // Tauri resizes the client area, but the title bar and borders count towards the launch cap.
    let outer = window.outer_size()?;
    let inner = window.inner_size()?;
    window.set_size(PhysicalSize::new(
        target
            .width
            .saturating_sub(outer.width.saturating_sub(inner.width)),
        target
            .height
            .saturating_sub(outer.height.saturating_sub(inner.height)),
    ))?;
    window.set_position(PhysicalPosition::new(
        work.position.x + ((work.size.width - target.width) / 2) as i32,
        work.position.y + ((work.size.height - target.height) / 2) as i32,
    ))
}

pub(super) fn show(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let window = app.get_window("main").ok_or("missing main window")?;
    // A display lookup or positioning failure must never leave the startup window hidden.
    let _ = fit(&window);
    window.show()?;
    let _ = window.set_focus();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_dimensions_follow_screen_scale_and_work_area() {
        for (screen, work, scale, expected) in [
            ((1920, 1080), (1920, 1040), 1., (1536, 864)),
            ((2560, 1440), (2560, 1320), 1., (1600, 1000)),
            ((2880, 1800), (2880, 1700), 2., (2304, 1440)),
            ((3840, 2160), (3840, 2020), 2., (3072, 1728)),
            ((6016, 3384), (6016, 3144), 2., (3200, 2000)),
            ((1280, 800), (970, 610), 1.25, (970, 610)),
        ] {
            assert_eq!(frame(screen.into(), work.into(), scale), expected.into());
        }
    }
}
