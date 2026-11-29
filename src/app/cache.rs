use super::*;

/// A least-recently-used cache of 300 DPI selection renders.
pub(super) struct DetailCache {
    entries: HashMap<u64, DetailImage>,
    order: VecDeque<u64>,
    estimated_bytes: usize,
    budget_bytes: usize,
}

impl DetailCache {
    pub(super) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            estimated_bytes: 0,
            budget_bytes: detail_cache_budget(),
        }
    }

    pub(super) fn contains(&self, id: u64) -> bool {
        self.entries.contains_key(&id)
    }

    pub(super) fn get(&self, id: u64) -> Option<&DetailImage> {
        self.entries.get(&id)
    }

    pub(super) fn get_mut(&mut self, id: u64) -> Option<&mut DetailImage> {
        self.entries.get_mut(&id)
    }

    pub(super) fn touch(&mut self, id: u64) {
        if !self.entries.contains_key(&id) {
            return;
        }
        self.order.retain(|cached| *cached != id);
        self.order.push_back(id);
    }

    pub(super) fn insert(&mut self, detail: DetailImage) {
        let id = detail.crop_id;
        self.remove(id);
        self.estimated_bytes = self
            .estimated_bytes
            .saturating_add(detail_estimated_bytes(&detail));
        self.order.push_back(id);
        self.entries.insert(id, detail);

        while self.entries.len() > 1
            && (self.entries.len() > DETAIL_CACHE_MAX_ENTRIES
                || self.estimated_bytes > self.budget_bytes)
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.remove(oldest);
        }
    }

    pub(super) fn remove(&mut self, id: u64) {
        if let Some(detail) = self.entries.remove(&id) {
            self.estimated_bytes = self
                .estimated_bytes
                .saturating_sub(detail_estimated_bytes(&detail));
            self.order.retain(|cached| *cached != id);
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.estimated_bytes = 0;
    }
}

fn detail_estimated_bytes(detail: &DetailImage) -> usize {
    // The base bitmap and the GPUI render are separate CPU-side copies.
    detail.base.as_raw().len().saturating_mul(2)
}

fn detail_cache_budget() -> usize {
    available_memory_bytes()
        .map(|available| available / 2)
        .unwrap_or(DETAIL_CACHE_FALLBACK_BUDGET)
        .min(DETAIL_CACHE_MAX_BUDGET)
}

fn available_memory_bytes() -> Option<usize> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let available = system.available_memory();
    (available > 0)
        .then(|| usize::try_from(available).ok())
        .flatten()
}
