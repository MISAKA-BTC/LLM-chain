use std::{collections::HashMap, sync::Arc};

struct Cached {
    operands: usize,
    last_use: u64,
    pipeline: Arc<wgpu::ComputePipeline>,
}

pub(super) struct PipelineCache {
    entries: HashMap<Arc<str>, Cached>,
    entry_limit: usize,
    source_limit: usize,
    source_bytes: usize,
    clock: u64,
    pub(super) compilations: usize,
}

impl PipelineCache {
    pub(super) fn new(entry_limit: usize, source_limit: usize) -> Self {
        Self { entries: HashMap::new(), entry_limit, source_limit, source_bytes: 0, clock: 0, compilations: 0 }
    }

    pub(super) fn get_or_compile(
        &mut self,
        source: &str,
        operands: usize,
        compile: impl FnOnce() -> Arc<wgpu::ComputePipeline>,
    ) -> Arc<wgpu::ComputePipeline> {
        self.clock = self.clock.saturating_add(1);
        if let Some(hit) = self.entries.get_mut(source) {
            if hit.operands == operands {
                hit.last_use = self.clock;
                return Arc::clone(&hit.pipeline);
            }
            self.entries.remove(source);
            self.source_bytes -= source.len();
        }
        let retain = self.entry_limit > 0 && source.len() <= self.source_limit;
        if retain {
            while self.entries.len() >= self.entry_limit || self.source_bytes > self.source_limit - source.len() {
                let oldest = self.entries.iter().min_by_key(|(_, entry)| entry.last_use).unwrap().0.clone();
                self.entries.remove(&oldest);
                self.source_bytes -= oldest.len();
            }
        }
        let pipeline = compile();
        self.compilations = self.compilations.saturating_add(1);
        if retain {
            self.source_bytes += source.len();
            self.entries.insert(Arc::from(source), Cached { operands, last_use: self.clock, pipeline: Arc::clone(&pipeline) });
        }
        pipeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GpuDevice;

    #[test]
    fn eviction_preserves_live_pipelines_and_obeys_both_limits() {
        let mut dev = match GpuDevice::new() {
            Ok(dev) => dev,
            Err(reason) => {
                eprintln!("skipping device cache test: {reason}");
                return;
            }
        };
        // Record, submit and read back through a device forced to recompile both
        // numerical kernels on each pass. Commands keep their own wgpu references.
        *dev.pipelines.get_mut().unwrap() = PipelineCache::new(1, 4 << 20);
        dev.check_integer_kernels().unwrap();
        dev.check_integer_kernels().unwrap();
        assert_eq!(dev.pipeline_count(), 4);
        let src = "@compute @workgroup_size(1) fn main() {}";
        let a = format!("{src} //a");
        let b = format!("{src} //b");
        let c = format!("{src} //c");
        let mut cache = PipelineCache::new(2, 3 * a.len());
        let lookup = |cache: &mut PipelineCache, src: &str, operands| {
            cache.get_or_compile(src, operands, || dev.compile_pipeline(src, operands))
        };
        let first = lookup(&mut cache, &a, 0);
        let second = lookup(&mut cache, &b, 0);
        assert!(Arc::ptr_eq(&lookup(&mut cache, &a, 0), &first));
        lookup(&mut cache, &c, 0);
        assert!(Arc::ptr_eq(&lookup(&mut cache, &a, 0), &first));
        let rebuilt = lookup(&mut cache, &b, 0);
        assert!(!Arc::ptr_eq(&rebuilt, &second));
        assert!(!Arc::ptr_eq(&lookup(&mut cache, &b, 1), &rebuilt));
        cache.source_limit = 2 * a.len();
        let large = format!("{src} //{}", "x".repeat(a.len()));
        lookup(&mut cache, &large, 0);
        assert_eq!(cache.entries.len(), 1);
        let oversize = format!("{large}{}", "x".repeat(a.len()));
        lookup(&mut cache, &oversize, 0);
        assert_eq!(cache.source_bytes, large.len());
        assert!(cache.entries.contains_key(large.as_str()));
        assert_eq!(cache.compilations, 7);
    }
}
