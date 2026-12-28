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
    #[serde(default)]
    pub last_native_names: HashMap<String, Option<String>>,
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
///   desktops to unclaimed pre-existing empty/unnamed columns or newly appended columns.
/// - On subsequent runs, prunes removed native GUIDs and imports newly created native desktops
///   as new columns.
/// - Syncs native desktop names (including renames and clears) onto workspaces whose names were
///   not customized in Seelen UI.
/// - Switches `active_workspace` to the `is_current` native desktop when it is newly imported
///   or when the user switched native desktops outside Seelen.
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

    let before_names_len = map.last_native_names.len();
    map.last_native_names
        .retain(|id, _| live_ids.contains(id.as_str()));
    if map.last_native_names.len() != before_names_len {
        outcome.changed = true;
    }

    let is_first_run = map.mapped_desktops.is_empty();
    let current_native_id = native_desktops
        .iter()
        .find(|vd| vd.is_current)
        .map(|vd| vd.id.as_str());
    let active_changed_offline =
        current_native_id.is_some() && map.last_active_native_id.as_deref() != current_native_id;

    let initial_cols: HashMap<MonitorId, usize> = monitors
        .iter()
        .map(|(monitor_id, monitor)| (monitor_id.clone(), monitor.workspaces.column_count()))
        .collect();
    let mut claimed_ws: HashMap<MonitorId, HashSet<WorkspaceId>> = HashMap::new();
    for per_monitor in map.mapped_desktops.values() {
        for (monitor_id, ws_id) in per_monitor {
            claimed_ws
                .entry(monitor_id.clone())
                .or_default()
                .insert(ws_id.clone());
        }
    }

    for (idx, vd) in native_desktops.iter().enumerate() {
        let prev_native_name = map.last_native_names.get(&vd.id).cloned();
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
                let mon_initial_cols = initial_cols.get(monitor_id).copied().unwrap_or(0);
                let mon_claimed = claimed_ws.entry(monitor_id.clone()).or_default();
                let ws_id = if is_first_run && idx < mon_initial_cols {
                    if let Some(cell) = monitor.workspaces.rows()[0].get(idx).filter(|cell| {
                        !mon_claimed.contains(&cell.id)
                            && (idx == 0 || (cell.windows.is_empty() && cell.name.is_none()))
                    }) {
                        cell.id.clone()
                    } else {
                        monitor.add_workspace_column();
                        monitor.workspaces.rows()[0].last().unwrap().id.clone()
                    }
                } else {
                    monitor.add_workspace_column();
                    monitor.workspaces.rows()[0].last().unwrap().id.clone()
                };

                mon_claimed.insert(ws_id.clone());
                map.mapped_desktops
                    .entry(vd.id.clone())
                    .or_default()
                    .insert(monitor_id.clone(), ws_id.clone());
                outcome.changed = true;
                (ws_id, true)
            };

            if let Some(ws) = monitor.workspaces.get_by_id_mut(&ws_id) {
                if let Some(prev) = &prev_native_name {
                    if &ws.name == prev && ws.name != vd.name {
                        ws.name = vd.name.clone();
                        outcome.changed = true;
                    }
                } else if ws.name.is_none() && vd.name.is_some() {
                    ws.name = vd.name.clone();
                    outcome.changed = true;
                }
            }

            if vd.is_current
                && (newly_mapped || active_changed_offline)
                && monitor.active_workspace_id() != &ws_id
                && monitor.set_active_workspace(&ws_id).is_ok()
            {
                outcome.active_switched = true;
            }
        }

        if map.last_native_names.get(&vd.id) != Some(&vd.name) {
            map.last_native_names.insert(vd.id.clone(), vd.name.clone());
            outcome.changed = true;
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
    fn first_run_does_not_collide_when_occupied_column_forces_append() {
        let m1 = mid("M1");
        let mut mon = VirtualDesktopMonitor::create();
        mon.add_workspace_column();
        let occupied_col1_id = mon.workspaces.rows()[0][1].id.clone();
        let wid = seelen_core::system_state::WindowIdentity::from_handle(4242);
        mon.workspaces.rows_mut()[0][1].windows.push(wid);
        let mut monitors = HashMap::from([(m1.clone(), mon)]);
        let mut map = NativeWorkspacesMap::default();
        let native = vec![
            vd("{VD-1}", None, true),
            vd("{VD-2}", None, false),
            vd("{VD-3}", None, false),
        ];

        reconcile_native_desktops(&mut monitors, &mut map, &native);
        let mon = &monitors[&m1];
        assert_eq!(mon.workspaces.column_count(), 4);

        let ws1 = resolve_mapped_workspace(&map, "{VD-1}", &m1).unwrap();
        let ws2 = resolve_mapped_workspace(&map, "{VD-2}", &m1).unwrap();
        let ws3 = resolve_mapped_workspace(&map, "{VD-3}", &m1).unwrap();
        assert_eq!(ws1, mon.workspaces.rows()[0][0].id);
        assert_ne!(ws2, occupied_col1_id);
        assert_ne!(ws3, occupied_col1_id);
        assert_ne!(ws2, ws3);
        assert_eq!(ws2, mon.workspaces.rows()[0][2].id);
        assert_eq!(ws3, mon.workspaces.rows()[0][3].id);
        assert_eq!(mon.workspaces.rows()[0][1].windows, vec![wid]);
    }

    #[test]
    fn subsequent_run_syncs_native_rename() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", Some("Work"), true)]);
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("Work")
        );

        let outcome = reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", Some("Projects"), true)],
        );
        assert!(outcome.changed);
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("Projects")
        );
        assert_eq!(
            map.last_native_names.get("{VD-1}"),
            Some(&Some("Projects".to_owned()))
        );
    }

    #[test]
    fn subsequent_run_clears_name_when_native_name_removed() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", Some("Work"), true)]);
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("Work")
        );

        let outcome =
            reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", None, true)]);
        assert!(outcome.changed);
        assert_eq!(monitors[&m1].workspaces.rows()[0][0].name, None);
        assert_eq!(map.last_native_names.get("{VD-1}"), Some(&None));
    }

    #[test]
    fn subsequent_run_preserves_custom_seelen_name_on_native_rename_or_clear() {
        let m1 = mid("M1");
        let mut monitors = HashMap::from([(m1.clone(), VirtualDesktopMonitor::create())]);
        let mut map = NativeWorkspacesMap::default();

        reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", Some("Work"), true)]);
        monitors.get_mut(&m1).unwrap().workspaces.rows_mut()[0][0].name =
            Some("MyCustom".to_owned());

        let outcome = reconcile_native_desktops(
            &mut monitors,
            &mut map,
            &[vd("{VD-1}", Some("Projects"), true)],
        );
        assert!(outcome.changed);
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("MyCustom")
        );
        assert_eq!(
            map.last_native_names.get("{VD-1}"),
            Some(&Some("Projects".to_owned()))
        );

        let outcome =
            reconcile_native_desktops(&mut monitors, &mut map, &[vd("{VD-1}", None, true)]);
        assert!(outcome.changed);
        assert_eq!(
            monitors[&m1].workspaces.rows()[0][0].name.as_deref(),
            Some("MyCustom")
        );
        assert_eq!(map.last_native_names.get("{VD-1}"), Some(&None));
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
