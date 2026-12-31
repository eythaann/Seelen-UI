use seelen_core::{
    resource::WidgetId,
    state::WmDragBehavior,
    system_state::{WindowHandle, ZOrder},
};

use crate::{
    error::{Result, ResultLogExt},
    platform::{hook::WindowEvent, window::Window},
    state::FULL_STATE,
    virtual_desktops::{MINIMIZED_BY_WORKSPACES, VdManager, VirtualDesktopEvent},
    widgets::{
        manager::WIDGET_MANAGER,
        window_manager::state_v2::{MINIMIZED_BY_STACK, TwmState, TwmStateEvent, WM_STATE},
    },
};

use super::{WindowManagerV2, cli::Axis};

impl WindowManagerV2 {
    fn system_move_size_end(window: &Window) -> Result<()> {
        let mut state = WM_STATE.lock();
        if !state.is_tiled(window) {
            return Ok(());
        }

        let initial_rect = window.get_rect_before_dragging()?;
        let end_rect = window.inner_rect()?;

        let initial_width = (initial_rect.right - initial_rect.left) as f32;
        let initial_height = (initial_rect.bottom - initial_rect.top) as f32;
        let new_width = (end_rect.right - end_rect.left) as f32;
        let new_height = (end_rect.bottom - end_rect.top) as f32;

        // not resized — only dragged/moved
        if initial_width == new_width && initial_height == new_height {
            let drag_behavior = FULL_STATE.load().settings.by_widget.wm.drag_behavior;
            if drag_behavior == WmDragBehavior::Swap {
                let current_rect = window.inner_rect()?;
                let Some((workspace_id, _)) = state.get_tree_for_window_mut(window) else {
                    return Ok(());
                };
                if let Some(face_id) =
                    state.get_nearest_tiled_window_to_rect(&current_rect, &workspace_id)
                {
                    let face = Window::from(face_id);
                    if &face != window && current_rect.intersection(&face.inner_rect()?).is_some() {
                        state.swap_tiled_windows(window, &face, &workspace_id)?;
                    }
                }
            }
            return Ok(());
        }

        if initial_width != new_width {
            let percentage_diff = (new_width - initial_width) / initial_width * 100.0;
            let axis = if end_rect.left == initial_rect.left {
                Axis::Right
            } else {
                Axis::Left
            };
            state.update_size(window, axis, percentage_diff, true)?;
            log::trace!("window width changed by: {percentage_diff}%");
        }

        if initial_height != new_height {
            let percentage_diff = (new_height - initial_height) / initial_height * 100.0;
            let axis = if end_rect.top == initial_rect.top {
                Axis::Bottom
            } else {
                Axis::Top
            };
            state.update_size(window, axis, percentage_diff, true)?;
            log::trace!("window height changed by: {percentage_diff}%");
        }
        Ok(())
    }

    fn synthetic_foreground_location_change(window: &Window) -> Result<()> {
        let drag_behavior = FULL_STATE.load().settings.by_widget.wm.drag_behavior;
        if drag_behavior != WmDragBehavior::Sort || !window.is_dragging() {
            return Ok(());
        }

        let mut state = WM_STATE.lock();
        if !state.is_tiled(window) {
            return Ok(());
        }

        let current_rect = window.inner_rect()?;
        let Some((workspace_id, _)) = state.get_tree_for_window_mut(window) else {
            return Ok(());
        };
        if let Some(face_id) = state.get_nearest_tiled_window_to_rect(&current_rect, &workspace_id)
        {
            let face = Window::from(face_id);
            if &face != window && current_rect.intersection(&face.inner_rect()?).is_some() {
                state.swap_tiled_windows(window, &face, &workspace_id)?;
            }
        }

        Ok(())
    }

    /// Moves the visible tiled windows of the workspace just below the focused one,
    /// and then the overlay webviews to the top so they are drawn above the layout.
    fn bring_layout_to_front(focused: &Window, tiled: &[WindowHandle]) {
        for &hwnd in tiled {
            if hwnd != focused.handle() {
                Window::from(hwnd).place_below(focused).log_error();
            }
        }

        let mut overlays = Vec::new();
        WIDGET_MANAGER
            .deployments
            .get(&WidgetId::known_wm(), |deploy| {
                deploy.pods.for_each(|(_, pod)| {
                    if let Some(hwnd) = pod.hwnd() {
                        overlays.push(hwnd);
                    }
                });
            });

        for hwnd in overlays {
            Window::from(hwnd).set_z_order(ZOrder::Top).log_error();
        }
    }

    pub fn process_window_event(event: WindowEvent, window: Window) -> Result<()> {
        // the state keeps tracking the windows while the widget is disabled,
        // but they should not be moved or reordered.
        let enabled = FULL_STATE.load().is_widget_enabled(&WidgetId::known_wm());
        match event {
            WindowEvent::Foregrounded if enabled => {
                let mut state = WM_STATE.lock();
                if state.pending_reservation.is_some() {
                    state.cancel_reservation();
                }

                if !state.is_managed(&window) {
                    return Ok(());
                }

                let tiled = if state.is_tiled(&window) {
                    state
                        .get_tree_for_window_mut(&window)
                        .map(|(_, tree)| {
                            tree.iter()
                                .filter_map(|n| n.active_window.map(|w| w.handle))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                drop(state);

                Self::bring_layout_to_front(&window, &tiled);
            }
            WindowEvent::ForegroundRectChanged if enabled => {
                Self::synthetic_foreground_location_change(&window)?;
            }
            WindowEvent::MoveSizeEnded if enabled => {
                Self::system_move_size_end(&window)?;
                Self::force_retiling()?;
            }
            WindowEvent::Minimized => {
                if MINIMIZED_BY_WORKSPACES.contains_sync(&window.handle()) {
                    return Ok(());
                }

                if MINIMIZED_BY_STACK.contains_sync(&window.handle()) {
                    return Ok(());
                }

                if WM_STATE.lock().is_managed(&window) {
                    WM_STATE.lock().remove(&window);
                    TwmState::send(TwmStateEvent::Changed);
                }
            }
            _ => {}
        };
        Ok(())
    }

    pub fn process_vd_event(event: VirtualDesktopEvent) -> Result<()> {
        let mut state = WM_STATE.lock();
        match event {
            VirtualDesktopEvent::DesktopChanged { .. } => {
                state.cancel_reservation();
                TwmState::send(TwmStateEvent::Changed);
            }
            VirtualDesktopEvent::WindowAdded { window, desktop } => {
                let window = &Window::from(window);
                // Windows imported onto an inactive workspace are minimized by `VdManager`
                // to hide them; manage them like startup does so they tile when restored.
                let should_manage = if MINIMIZED_BY_WORKSPACES.contains_sync(&window.handle()) {
                    Self::should_be_managed_ignoring_minimized(window)
                } else {
                    Self::should_be_managed(window)
                };
                if !state.is_managed(window) && should_manage {
                    state.add_to_layout(window, &desktop);
                    TwmState::send(TwmStateEvent::Changed);
                }
            }
            VirtualDesktopEvent::WindowMoved { window, desktop } => {
                let window = &Window::from(window);
                if state.is_managed(window) {
                    state.remove(window);
                    state.add_to_layout(window, &desktop);
                    TwmState::send(TwmStateEvent::Changed);
                }
            }
            VirtualDesktopEvent::DesktopDestroyed(workspace_id) => {
                // its windows were already moved out via WindowMoved events
                state.remove_workspace(&workspace_id);
                TwmState::send(TwmStateEvent::Changed);
            }
            VirtualDesktopEvent::WindowRemoved { window } => {
                let window = &Window::from(window);
                if state.is_managed(window) {
                    state.remove(window);
                    TwmState::send(TwmStateEvent::Changed);
                }
            }
            VirtualDesktopEvent::WindowUnminimizedByUser { window } => {
                let window = &Window::from(window);
                if state.is_managed(window) {
                    state.set_stack_active_window(window)?;
                } else if Self::should_be_managed(window) {
                    let desktop = VdManager::instance().workspace_of(window)?;
                    state.add_to_layout(window, &desktop);
                    TwmState::send(TwmStateEvent::Changed);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
