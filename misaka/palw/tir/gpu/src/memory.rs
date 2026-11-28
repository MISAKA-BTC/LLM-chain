//! Device capacity advertised by the cell worker at startup.
use crate::GpuDevice;

impl GpuDevice {
    /// Available separate pool after applying the operator's configured limit.
    pub fn limited_pool_bytes(&self, limit: Option<std::num::NonZeroU64>) -> Result<Option<u64>, String> {
        match (self.separate_pool_bytes()?, limit) {
            (Some(bytes), Some(limit)) => Ok(Some(bytes.min(limit.get()))),
            (None, Some(_)) => Err("a separate device pool requires a discrete adapter".into()),
            (capacity, None) => Ok(capacity),
        }
    }

    pub(crate) fn separate_pool_bytes(&self) -> Result<Option<u64>, String> {
        #[cfg(target_os = "macos")]
        if self.info.backend == wgpu::Backend::Metal {
            use objc2_metal::MTLDevice;
            // SAFETY: the guard owns the adapter reference while we query its properties.
            let adapter = unsafe { self.adapter.as_hal::<wgpu::hal::api::Metal>() }.ok_or("Metal adapter unavailable")?;
            let device = adapter.raw_device();
            return if device.hasUnifiedMemory() {
                Ok(None)
            } else {
                available_pool(device.recommendedMaxWorkingSetSize().saturating_sub(device.currentAllocatedSize() as u64))
            };
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if self.info.backend == wgpu::Backend::Vulkan {
            use ash::vk;
            match self.info.device_type {
                wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu => return Ok(None),
                wgpu::DeviceType::DiscreteGpu => (),
                _ => return Err("Vulkan adapter has unknown memory topology".into()),
            }
            // SAFETY: both handles come from the same borrowed live adapter. These
            // queries return by value and do not create, destroy or mutate resources.
            let adapter = unsafe { self.adapter.as_hal::<wgpu::hal::api::Vulkan>() }.ok_or("Vulkan adapter unavailable")?;
            let shared = adapter.shared_instance();
            let instance = shared.raw_instance();
            let physical = adapter.raw_physical_device();
            let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            let has_budget = shared.instance_api_version() >= vk::API_VERSION_1_1
                && adapter.physical_device_capabilities().supports_extension(ash::ext::memory_budget::NAME);
            let memory = if has_budget {
                let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
                unsafe { instance.get_physical_device_memory_properties2(physical, &mut properties) };
                properties.memory_properties
            } else {
                unsafe { instance.get_physical_device_memory_properties(physical) }
            };
            // The V1 handshake has one pool; a single allocation cannot span heaps.
            let heaps =
                memory.memory_heaps_as_slice().iter().enumerate().filter(|(_, h)| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL));
            let available =
                largest_heap(heaps.map(|(i, h)| (h.size, has_budget.then_some((budget.heap_budget[i], budget.heap_usage[i])))));
            return available_pool(available);
        }
        Err(format!("unknown memory topology for {}", self.describe()))
    }
}

fn available_pool(bytes: u64) -> Result<Option<u64>, String> {
    if bytes == 0 {
        return Err("device has no available local heap for a cell worker".into());
    }
    Ok(Some(bytes))
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn largest_heap(heaps: impl Iterator<Item = (u64, Option<(u64, u64)>)>) -> u64 {
    heaps
        .map(|(size, observation)| observation.map_or(size, |(budget, used)| size.min(budget).saturating_sub(used)))
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_local_heaps_are_separate_and_usage_can_exceed_budget() {
        assert_eq!(largest_heap([(8, Some((7, 2))), (10, Some((6, 5)))].into_iter()), 5);
        assert_eq!(largest_heap([(5, Some((12, 1)))].into_iter()), 4);
        assert!(available_pool(largest_heap([(5, Some((4, 6)))].into_iter())).is_err());
        assert_eq!(largest_heap([(3, None), (7, None)].into_iter()), 7);
    }
}
