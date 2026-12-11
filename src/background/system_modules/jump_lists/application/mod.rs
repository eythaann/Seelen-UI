#[cfg(windows)]
mod windows;

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
};

use seelen_core::system_state::{AppJumpList, JumpListEntry};

use crate::{
    error::{Result, ResultLogExt},
    event_manager,
    utils::lock_free::TracedMutex,
};

use super::domain::{JumpListApp, JumpListsEvent, JumpListsSystem};

#[cfg(windows)]
type Platform = windows::WindowsJumpLists;

pub struct JumpListsManager {
    platform: Platform,
    /// Jump Lists already read, with the `generation` they were read on. Stale lists are kept so
    /// their entries can still be launched until they are read again.
    cache: TracedMutex<HashMap<JumpListApp, (u64, AppJumpList)>>,
    /// Bumped each time any Jump List changes on disk.
    generation: Arc<AtomicU64>,
}

event_manager!(JumpListsManager, JumpListsEvent);

impl JumpListsManager {
    pub fn instance() -> &'static Self {
        static MANAGER: LazyLock<JumpListsManager> = LazyLock::new(|| {
            let mut m = JumpListsManager::create();
            m.init().log_error();
            m
        });
        &MANAGER
    }

    fn create() -> Self {
        Self {
            platform: Platform::create(),
            cache: TracedMutex::new(HashMap::new()),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn init(&mut self) -> Result<()> {
        let generation = self.generation.clone();
        self.platform.init(move |event| {
            generation.fetch_add(1, Ordering::SeqCst);
            Self::send(event);
        })
    }

    pub fn get_jump_list(&self, app: JumpListApp) -> Result<AppJumpList> {
        // read before the platform call, so a change during the read leaves the list stale
        let generation = self.generation.load(Ordering::SeqCst);
        if let Some((cached_on, list)) = self.cache.lock().get(&app)
            && *cached_on == generation
        {
            return Ok(list.clone());
        }
        let list = self.platform.get_jump_list(&app)?;
        self.cache.lock().insert(app, (generation, list.clone()));
        Ok(list)
    }

    pub fn launch_entry(&self, entry_id: &str) -> Result<()> {
        let (entry, app) = self.find_entry(entry_id)?;
        self.platform.launch_entry(&entry, &app)
    }

    pub fn remove_entry(&self, entry_id: &str) -> Result<()> {
        let (entry, _) = self.find_entry(entry_id)?;
        self.platform.remove_entry(&entry)?;
        self.generation.fetch_add(1, Ordering::SeqCst);
        Self::send(JumpListsEvent::Changed);
        Ok(())
    }

    pub fn set_entry_pinned(&self, entry_id: &str, pinned: bool) -> Result<()> {
        let (entry, _) = self.find_entry(entry_id)?;
        self.platform.set_entry_pinned(&entry, pinned)?;
        self.generation.fetch_add(1, Ordering::SeqCst);
        Self::send(JumpListsEvent::Changed);
        Ok(())
    }

    fn find_entry(&self, entry_id: &str) -> Result<(JumpListEntry, JumpListApp)> {
        self.cache
            .lock()
            .iter()
            .find_map(|(app, (_, list))| {
                list.categories
                    .iter()
                    .flat_map(|c| &c.items)
                    .find(|e| e.id == entry_id)
                    .map(|e| (e.clone(), app.clone()))
            })
            .ok_or_else(|| format!("Jump List entry not found: {entry_id}").into())
    }
}
