use std::collections::{HashMap, HashSet};

use seelen_core::{
    state::{VirtualDesktopMonitor, WorkspaceId},
    system_state::MonitorId,
};
use serde::{Deserialize, Serialize};

use crate::platform::virtual_desktop::NativeVirtualDesktop;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeWorkspacesMap {
    #[serde(default)]
    pub mapped_desktops: HashMap<String, HashMap<MonitorId, WorkspaceId>>,
    pub last_active_native_id: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NativeReconcileOutcome {
    pub changed: bool,
    pub active_switched: bool,
}

/// Pure reconciliation between the OS native virtual desktops and Seelen's per-monitor
/// `WorkspaceGrid`s.
///
/// - On first run (`mapped_desktops` is empty), maps `VD[0]` to column 0 and extra native
///   desktops to existing or newly appended columns.
/// - On subsequent runs, prunes removed native GUIDs and imports newly created native desktops
///   as new columns.
/// - Copies native desktop names only onto unnamed Seelen workspaces so custom names survive.
/// - Switches `active_workspace` to the `is_current` native desktop when it is newly imported
///   or when the user switched native desktops while Seelen was closed.
pub fn reconcile_native_desktops(
    monitors: &mut HashMap<MonitorId, VirtualDesktopMonitor>,
    map: &mut NativeWorkspacesMap,
    native_desktops: &[NativeVirtualDesktop],
) -> NativeReconcileOutcome {
    let mut outcome = NativeReconcileOutcome::default();
    if native_desktops.is_empty() {
        return outcome;
    }

    let live_ids: HashSet<&str> = native_desktops.iter().map(|vd| vd.id.as_str()).collect();
    let before_len = map.mapped_desktops.len();
    map.mapped_desktops
        .retain(|id, _| live_ids.contains(id.as_str()));
    if map.mapped_desktops.len() != before_len {
        outcome.changed = true;
    }

    let is_first_run = map.mapped_desktops.is_empty();
    let current_native_id = native_desktops
        .iter()
        .find(|vd| vd.is_current)
        .map(|vd| vd.id.as_str());
    let active_changed_offline =
        current_native_id.is_some() && map.last_active_native_id.as_deref() != current_native_id;

    for (idx, vd) in native_desktops.iter().enumerate() {
        for (monitor_id, monitor) in monitors.iter_mut() {
            let existing_ws = map
                .mapped_desktops
                .get(&vd.id)
                .and_then(|per_monitor| per_monitor.get(monitor_id))
                .filter(|ws_id| monitor.workspaces.contains(ws_id))
                .cloned();

            let (ws_id, newly_mapped) = if let Some(ws_id) = existing_ws {
                (ws_id, false)
            } else {
                let ws_id = if is_first_run {
                    if let Some(cell) = monitor.workspaces.rows()[0]
                        .get(idx)
                        .filter(|cell| idx == 0 || (cell.windows.is_empty() && cell.name.is_none()))
                    {
                        cell.id.clone()
                    } else {
                        monitor.add_workspace_column();
                        monitor.workspaces.rows()[0].last().unwrap().id.clone()
                    }
                } else {
                    monitor.add_workspace_column();
                    monitor.workspaces.rows()[0].last().unwrap().id.clone()
                };

                map.mapped_desktops
                    .entry(vd.id.clone())
                    .or_default()
                    .insert(monitor_id.clone(), ws_id.clone());
                outcome.changed = true;
                (ws_id, true)
            };

            if let Some(name) = vd.name.as_deref()
                && let Some(ws) = monitor.workspaces.get_by_id_mut(&ws_id)
                && ws.name.is_none()
            {
                ws.name = Some(name.to_owned());
                outcome.changed = true;
            }

            if vd.is_current
                && (newly_mapped || active_changed_offline)
                && monitor.active_workspace_id() != &ws_id
                && monitor.set_active_workspace(&ws_id).is_ok()
            {
                outcome.active_switched = true;
            }
        }
    }

    let next_active = current_native_id.map(str::to_owned);
    if map.last_active_native_id != next_active {
        map.last_active_native_id = next_active;
        outcome.changed = true;
    }

    outcome
}

/// Resolves the mapped Seelen workspace id for a given `(native_vd_id, monitor_id)`.
pub fn resolve_mapped_workspace(
    map: &NativeWorkspacesMap,
    native_vd_id: &str,
    monitor_id: &MonitorId,
) -> Option<WorkspaceId> {
    map.mapped_desktops
        .get(native_vd_id)
        .and_then(|per_monitor| per_monitor.get(monitor_id))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mid(s: &str) -> MonitorId {
        MonitorId(s.to_owned())
    }

    fn vd(id: &str, name: Option<&str>, is_current: bool) -> NativeVirtualDesktop {
        NativeVirtualDesktop {
            id: id.to_owned(),
            name: name.map(str::to_owned),
            is_current,
        }
    }

    #[test]
    fn first_run_maps_vd0_and_imports_extra_columns() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", Some("Main"), false),
            vd("{VD-2}", Some("Work"), true),
        ];

        let outcome = reconcile_native_desktops(&mut monitors, &mut map, &native);
        assert!(outcome.changed);
        assert!(outcome.active_switched);

        let mon = &monitors[&m1];
        assert_eq!(mon.workspaces.column_count(), 2);
        let ws0 = &mon.workspaces.rows()[0][0];
        let ws1 = &mon.workspaces.rows()[0][1];
        assert_eq!(ws0.name.as_deref(), Some("Main"));
        assert_eq!(ws1.name.as_deref(), Some("Work"));
        assert_eq!(mon.active_workspace_id(), &ws1.id);
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-1}", &m1),
            Some(ws0.id.clone())
        );
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(ws1.id.clone())
        );
        assert_eq!(map.last_active_native_id.as_deref(), Some("{VD-2}"));
    }

    #[test]
    fn first_run_reuses_existing_columns_without_duplicating() {
        let m1 = mid("M1");
        let mut mon = VirtualDesktopMonitor::create();
        mon.add_workspace_column();
        let mut monitors = HashMap::from([(m1.clone(), mon)]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", None, true),
            vd("{VD-2}", Some("Second"), false),
        ];

        reconcile_native_desktops(&mut monitors, &mut map, &native);
        assert_eq!(monitors[&m1].workspaces.column_count(), 2);
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-1}", &m1),
            Some(monitors[&m1].workspaces.rows()[0][0].id.clone())
        );
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(monitors[&m1].workspaces.rows()[0][1].id.clone())
        );
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][1].name.as_deref(),
            Some("Second")
        );
    }

    #[test]
    fn first_run_appends_column_when_existing_non_zero_column_is_named() {
        let m1 = mid("M1");
        let mut mon = VirtualDesktopMonitor::create();
        mon.add_workspace_column();
        let existing_col1_id = mon.workspaces.rows()[0][1].id.clone();
        mon.workspaces.rows_mut()[0][1].name = Some("PreExisting".to_owned());
        let mut monitors = HashMap::from([(m1.clone(), mon)]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", Some("Main"), true),
            vd("{VD-2}", Some("Native2"), false),
        ];

        reconcile_native_desktops(&mut monitors, &mut map, &native);
        let mon = &monitors[&m1];
        assert_eq!(mon.workspaces.column_count(), 3);
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-1}", &m1),
            Some(mon.workspaces.rows()[0][0].id.clone())
        );
        assert_ne!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(existing_col1_id)
        );
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(mon.workspaces.rows()[0][2].id.clone())
        );
        assert_eq!(
            mon.workspaces.rows()[0][1].name.as_deref(),
            Some("PreExisting")
        );
        assert_eq!(mon.workspaces.rows()[0][2].name.as_deref(), Some("Native2"));
    }

    #[test]
    fn first_run_appends_column_when_existing_non_zero_column_has_windows() {
        let m1 = mid("M1");
        let mut mon = VirtualDesktopMonitor::create();
        mon.add_workspace_column();
        let existing_col1_id = mon.workspaces.rows()[0][1].id.clone();
        let wid = seelen_core::system_state::WindowIdentity::from_handle(12345);
        mon.workspaces.rows_mut()[0][1].windows.push(wid);
        let mut monitors = HashMap::from([(m1.clone(), mon)]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", Some("Main"), true),
            vd("{VD-2}", Some("Native2"), false),
        ];

        reconcile_native_desktops(&mut monitors, &mut map, &native);
        let mon = &monitors[&m1];
        assert_eq!(mon.workspaces.column_count(), 3);
        assert_ne!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(existing_col1_id)
        );
        assert_eq!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            Some(mon.workspaces.rows()[0][2].id.clone())
        );
        assert_eq!(mon.workspaces.rows()[0][1].windows, vec![wid]);
    }

    #[test]
    fn subsequent_run_imports_offline_created_desktop_and_switches_if_current() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", Some("One"), true)]);
        let ws1_id = monitors[&m1].workspaces.rows()[0][0].id.clone();

        let outcome = reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[
                vd("{VD-1}", Some("One"), false),
                vd("{VD-2}", Some("Offline"), true),
            ],
        );
        assert!(outcome.changed);
        assert!(outcome.active_switched);
        assert_eq!(monitors[&m1].workspaces.column_count(), 2);
        let ws2 = &monitors[&m1].workspaces.rows()[0][1];
        assert_eq!(ws2.name.as_deref(), Some("Offline"));
        assert_eq!(monitors[&m1].active_workspace_id(), &ws2.id);
        assert_eq!(resolve_mapped_workspace(&map, "{VD-1}", &m1), Some(ws1_id));
    }

    #[test]
    fn subsequent_run_prunes_removed_desktop_mappings() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", None, true), vd("{VD-2}", None, false)],
        );
        let outcome =
            reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", None, true)]);
        assert!(outcome.changed);
        assert!(!map.mapped_desktops.contains_key("{VD-2}"));
        assert!(map.mapped_desktops.contains_key("{VD-1}"));
    }

    #[test]
    fn offline_switch_updates_active_workspace_to_current_native_desktop() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", None, true), vd("{VD-2}", None, false)],
        );
        let ws2_id = monitors[&m1].workspaces.rows()[0][1].id.clone();

        let outcome = reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", None, false), vd("{VD-2}", None, true)],
        );
        assert!(outcome.active_switched);
        assert_eq!(monitors[&m1].active_workspace_id(), &ws2_id);
        assert_eq!(map.last_active_native_id.as_deref(), Some("{VD-2}"));
    }

    #[test]
    fn preserves_existing_custom_workspace_name() {
        let m1 = mid("M1");
        let mut mon = VirtualDesktopMonitor::create();
        mon.workspaces.rows_mut()[0][0].name = Some("Custom".to_owned());
        let mut monitors = HashMap::from([(m1.clone(), mon)]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", Some("Native"), true)],
        );
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("Custom")
        );
    }

    #[test]
    fn multi_monitor_maps_each_native_desktop_independently() {
        let m1 = mid("M1");
        let m2 = mid("M2");
        let mut monitors = HashMap::from([
            (m1.clone(), VirtualDesktopMonitor::create()),
            (m2.clone(), VirtualDesktopMonitor::create()),
        ]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", Some("A"), true),
            vd("{VD-2}", Some("B"), false),
        ];

        reconcile_native_desktops(&mut monitors, &mut map, &native);
        assert_eq!(monitors[&m1].workspaces.column_count(), 2);
        assert_eq!(monitors[&m2].workspaces.column_count(), 2);
        assert_ne!(
            resolve_mapped_workspace(&map, "{VD-2}", &m1),
            resolve_mapped_workspace(&map, "{VD-2}", &m2)
        );
    }
}
