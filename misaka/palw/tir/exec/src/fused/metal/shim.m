// A small Objective-C bridge to Metal for misaka-palw-tir-exec's fused unit-row kernels. Compiles the kernel from source at first use
// (no offline toolchain needed), runs one dispatch per call on shared-storage buffers.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <CommonCrypto/CommonDigest.h>
#include <sys/sysctl.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>
#include <math.h>

static id<MTLDevice> g_device;
static id<MTLCommandQueue> g_queue;
static id<MTLComputePipelineState> g_pipe;
static id<MTLComputePipelineState> g_pipe_gdn;
static id<MTLComputePipelineState> g_gemv, g_scores, g_values, g_exp;
static NSLock* g_lock;
static BOOL g_simd_gemv;
static int g_state; // 0 = untried, 1 = ready, -1 = unavailable

static const char* KERNEL_SRC =
#include "unit_rows.inc"
;

static int ensure(void) {
    if (g_state != 0) return g_state;
    @autoreleasepool {
        g_lock = [[NSLock alloc] init];
        g_device = MTLCreateSystemDefaultDevice();
        if (!g_device) { g_state = -1; return g_state; }
        g_queue = [g_device newCommandQueue];
        NSError* err = nil;
        MTLCompileOptions *options = [MTLCompileOptions new];
        g_simd_gemv = [g_device supportsFamily:MTLGPUFamilyApple7];
        options.preprocessorMacros = @{@"PGM_SIMD_GEMV": @(g_simd_gemv ? 1 : 0)};
        id<MTLLibrary> lib = [g_device newLibraryWithSource:[NSString stringWithUTF8String:KERNEL_SRC] options:options error:&err];
        if (!lib) { g_state = -1; return g_state; }
        id<MTLFunction> fn = [lib newFunctionWithName:@"unit_rows"];
        if (!fn) { g_state = -1; return g_state; }
        g_pipe = [g_device newComputePipelineStateWithFunction:fn error:&err];
        id<MTLFunction> gf = [lib newFunctionWithName:@"gdn_rows"];
        g_pipe_gdn = gf ? [g_device newComputePipelineStateWithFunction:gf error:&err] : nil;
        id<MTLFunction> gemv = [lib newFunctionWithName:@"gemv_i8_i16"];
        g_gemv = gemv ? [g_device newComputePipelineStateWithFunction:gemv error:&err] : nil;
        id<MTLFunction> scores = [lib newFunctionWithName:@"gqa_scores"];
        g_scores = scores ? [g_device newComputePipelineStateWithFunction:scores error:&err] : nil;
        id<MTLFunction> values = [lib newFunctionWithName:@"gqa_values"];
        g_values = values ? [g_device newComputePipelineStateWithFunction:values error:&err] : nil;
        id<MTLFunction> exp = [lib newFunctionWithName:@"int_exp_q24"];
        g_exp = exp ? [g_device newComputePipelineStateWithFunction:exp error:&err] : nil;
        g_state = (g_pipe && g_pipe_gdn) ? 1 : -1;
    }
    return g_state;
}

int tir_metal_available(void) {
    static NSObject* once;
    @synchronized([NSObject class]) { (void)once; return ensure() == 1; }
}

// This observation does not initialize the GPU or select a numerical backend.
int tir_host_thermal_state(void) {
    @autoreleasepool {
        switch (NSProcessInfo.processInfo.thermalState) {
            case NSProcessInfoThermalStateNominal: return 0;
            case NSProcessInfoThermalStateFair: return 1;
            case NSProcessInfoThermalStateSerious: return 2;
            case NSProcessInfoThermalStateCritical: return 3;
            default: return -1;
        }
    }
}

// Local provenance from the same device, options and source used by ensure().
int tir_metal_environment(char name[256], char os_build[128], uint64_t *registry_id,
                          uint8_t flags[2], uint8_t source_sha256[CC_SHA256_DIGEST_LENGTH]) {
    @synchronized([NSObject class]) {
        if (ensure() != 1) return -1;
        if (![g_device.name getCString:name maxLength:256 encoding:NSUTF8StringEncoding]) return -1;
        size_t n = 128;
        if (sysctlbyname("kern.osversion", os_build, &n, NULL, 0) != 0) return -1;
        *registry_id = g_device.registryID;
        flags[0] = g_device.hasUnifiedMemory;
        flags[1] = g_simd_gemv;
        CC_SHA256(KERNEL_SRC, (CC_LONG)strlen(KERNEL_SRC), source_sha256);
        return 0;
    }
}

// The command lock is also the device admission lock. A bounded shared heap
// is used by one dispatch at a time. A tiled GEMV may keep its fenced buffers
// until its final tile, or until another kernel needs the shared slot.
static NSUInteger g_budget, g_peak_reserved, g_peak_allocated;
static uint64_t g_refusals, g_host_copies_in, g_host_copies_out;
static uint64_t g_max_readback;
static void record_readback(NSUInteger bytes) {
    g_host_copies_out += bytes;
    g_max_readback = MAX(g_max_readback, bytes);
}
static uint64_t g_heap_allocations, g_gemv_reuses, g_gemv_weight_copies, g_gemv_activation_copies, g_gemv_aliased_bytes;
// Device-visible mappings share the process cap with command scratch. The
// host lender revokes its address before munmap; all commands are fenced.
@interface TirHistoryPage : NSObject
@property(nonatomic, strong) id<MTLHeap> heap;
@property(nonatomic, strong) id<MTLBuffer> buffer;
@property(nonatomic) NSUInteger valid;
@end
@implementation TirHistoryPage
@end

static NSMutableDictionary<NSNumber *, TirHistoryPage *> *g_history;
static NSUInteger g_history_reserved;
static uint64_t g_history_copies, g_history_reused;
static NSMutableDictionary<NSValue *, id<MTLBuffer>> *g_registrations;
static NSUInteger g_resident_reserved, g_resident_allocated;
static uintptr_t g_registration_job;
static uint64_t g_registration_hits;
static void forget_registrations(void) {
    g_history = nil;
    g_history_reserved = 0;
    g_registrations = nil;
    g_resident_reserved = g_resident_allocated = 0;
    g_registration_job = 0;
}
void tir_metal_finish_registration(uintptr_t job, const void *mapping) {
    @synchronized([NSObject class]) {
        if (job && g_registration_job == job) {
            forget_registrations();
        } else if (mapping && g_registrations) {
            @autoreleasepool {
                NSValue *key = [NSValue valueWithPointer:mapping];
                id<MTLBuffer> w = g_registrations[key];
                g_resident_reserved -= w.length;
                g_resident_allocated -= w.allocatedSize;
                [g_registrations removeObjectForKey:key];
            }
        }
    }
}
static uintptr_t g_gemv_owner;
static id<MTLHeap> g_gemv_heap;
static id<MTLBuffer> g_weights, g_activation, g_result;

static void release_gemv_buffers(void) {
    g_gemv_owner = 0;
    g_weights = nil;
    g_activation = nil;
    g_result = nil;
    g_gemv_heap = nil;
}

void tir_metal_finish_gemv(uintptr_t owner) {
    @synchronized([NSObject class]) {
        if (owner && g_gemv_owner == owner) release_gemv_buffers();
    }
}

static uint64_t g_gpu_samples, g_gpu_ns, g_gpu_max_ns, g_gpu_histogram[64];

// Driver-accounted allocations on this process's Metal device, including
// allocations outside the bounded buffer heap. Caller holds the command lock.
static uint64_t g_memory_sample_count, g_sampled_device_peak, g_completed_commands;
static uint64_t sample_device_allocations(void) {
    uint64_t bytes = g_device.currentAllocatedSize;
    g_sampled_device_peak = MAX(g_sampled_device_peak, bytes);
    ++g_memory_sample_count;
    return bytes;
}

int tir_metal_device_memory(uint64_t out[4]) {
    @synchronized([NSObject class]) {
        if (!g_device) return -1;
        out[0] = sample_device_allocations();
        out[1] = g_sampled_device_peak;
        out[2] = g_device.recommendedMaxWorkingSetSize;
        out[3] = g_memory_sample_count;
        return 0;
    }
}

// Aggregate completed command durations in power-of-two nanosecond buckets.
static void completed(id<MTLCommandBuffer> cmd) {
    if ((g_completed_commands++ % 256) == 0) sample_device_allocations();
    double ns = (cmd.GPUEndTime - cmd.GPUStartTime) * 1e9;
    if (!isfinite(ns) || ns < 1 || ns >= (double)(UINT64_C(1) << 63)) return;
    uint64_t ticks = (uint64_t)ceil(ns);
    unsigned bucket = ticks <= 1 ? 0 : 64 - __builtin_clzll(ticks - 1);
    if (UINT64_MAX - g_gpu_ns < ticks) return;
    ++g_gpu_samples;
    g_gpu_ns += ticks;
    g_gpu_max_ns = MAX(g_gpu_max_ns, ticks);
    ++g_gpu_histogram[bucket];
}

int tir_metal_set_budget(uint64_t bytes) {
    @synchronized([NSObject class]) {
        if (!bytes || ensure() != 1 || !g_device.hasUnifiedMemory) return -1;
        // Existing host leases may have been quoted against this cap.
        if (g_budget && bytes > g_budget) return -2;
        if (g_budget != bytes) { release_gemv_buffers(); forget_registrations(); }
        g_budget = bytes;
        return 0;
    }
}

void tir_metal_memory_stats(uint64_t *out) {
    @synchronized([NSObject class]) {
        out[0] = g_budget;
        out[1] = g_peak_reserved;
        out[2] = g_peak_allocated;
        out[3] = g_refusals;
        out[4] = g_host_copies_in;
        out[5] = g_host_copies_out;
        out[6] = g_gpu_samples;
        out[7] = g_gpu_ns;
        out[8] = 0;
        out[9] = g_heap_allocations;
        out[10] = g_gemv_reuses;
        out[11] = g_gemv_heap ? g_gemv_heap.size : 0;
        out[12] = g_gpu_max_ns;
        out[13] = g_gemv_weight_copies;
        out[14] = g_gemv_activation_copies;
        out[15] = g_gemv_aliased_bytes;
        out[16] = g_registration_hits;
        out[17] = g_resident_reserved - g_history_reserved;
        out[18] = g_history_copies;
        out[19] = g_history_reused;
        out[20] = g_history_reserved;
        out[21] = g_max_readback;
        uint64_t target = g_gpu_samples - g_gpu_samples / 20;
        for (unsigned i = 0; i < 64 && target; ++i) {
            if (g_gpu_histogram[i] >= target) { out[8] = UINT64_C(1) << i; break; }
            target -= g_gpu_histogram[i];
        }
    }
}

static NSUInteger heap_size(const NSUInteger *lengths, NSUInteger count) {
    NSUInteger total = 0;
    for (NSUInteger i = 0; i < count; ++i) {
        if (!lengths[i] || lengths[i] > g_device.maxBufferLength) return 0;
        MTLSizeAndAlign sa = [g_device heapBufferSizeAndAlignWithLength:lengths[i] options:MTLResourceStorageModeShared];
        if (!sa.align || !sa.size) return 0;
        NSUInteger pad = (sa.align - total % sa.align) % sa.align;
        if (__builtin_add_overflow(total, pad, &total) || __builtin_add_overflow(total, sa.size, &total)) return 0;
    }
    NSUInteger page = (NSUInteger)getpagesize();
    NSUInteger pad = (page - total % page) % page;
    return __builtin_add_overflow(total, pad, &total) ? 0 : total;
}

// 2 means the command did not allocate or submit any work and may use the CPU.
static int admit(const NSUInteger *lengths, NSUInteger count, id<MTLHeap> *heap) {
    if (!g_budget) return 0;
    if (g_gemv_owner) release_gemv_buffers();
    NSUInteger size = heap_size(lengths, count);
    if (!size || size > g_budget) { ++g_refusals; return 2; }
    if (g_resident_reserved > g_budget - size) forget_registrations();
    MTLHeapDescriptor *descriptor = [MTLHeapDescriptor new];
    descriptor.storageMode = MTLStorageModeShared;
    descriptor.size = size;
    *heap = [g_device newHeapWithDescriptor:descriptor];
    if (!*heap) return -2;
    ++g_heap_allocations;
    g_peak_reserved = MAX(g_peak_reserved, size + g_resident_reserved);
    return 0;
}

static id<MTLBuffer> buffer(id<MTLHeap> heap, const void *src, NSUInteger length) {
    id<MTLBuffer> result;
    if (heap) {
        result = [heap newBufferWithLength:length options:MTLResourceStorageModeShared];
        if (result && src) memcpy(result.contents, src, length);
        g_peak_allocated = MAX(g_peak_allocated, heap.currentAllocatedSize + g_resident_allocated);
    } else {
        result = src ? [g_device newBufferWithBytes:src length:length options:MTLResourceStorageModeShared]
                     : [g_device newBufferWithLength:length options:MTLResourceStorageModeShared];
    }
    if (result && src) g_host_copies_in += length;
    return result;
}

static BOOL fits_rows(NSUInteger rows, NSUInteger row_bytes, NSUInteger common_bytes, NSUInteger result_bytes) {
    NSUInteger lengths[] = {rows * row_bytes, common_bytes, rows * result_bytes};
    NSUInteger count = 3;
    if (!common_bytes) {
        lengths[1] = lengths[2];
        count = 2;
    }
    NSUInteger size = heap_size(lengths, count);
    return size && size <= g_budget;
}

uint32_t tir_metal_fit_rows(uint32_t max_rows, size_t row_bytes, size_t common_bytes, size_t result_bytes) {
    @synchronized([NSObject class]) {
        if (!g_budget) return max_rows;
        // Repeated tiles use the same dimensions. This quote owns no buffers;
        // admit() still checks the live budget before creating any heap.
        static struct {
            NSUInteger budget, row_bytes, common_bytes, result_bytes;
            uint32_t max_rows, rows;
        } last;
        if (last.budget == g_budget && last.max_rows == max_rows && last.row_bytes == row_bytes &&
            last.common_bytes == common_bytes && last.result_bytes == result_bytes) return last.rows;
        uint32_t rows = max_rows;
        if (!fits_rows(rows, row_bytes, common_bytes, result_bytes)) {
            NSUInteger lo = 0, hi = max_rows;
            while (lo < hi) {
                NSUInteger mid = lo + (hi - lo + 1) / 2;
                if (fits_rows(mid, row_bytes, common_bytes, result_bytes)) lo = mid;
                else hi = mid - 1;
            }
            if (!lo) { ++g_refusals; return 0; }
            rows = (uint32_t)lo;
        }
        last.budget = g_budget;
        last.max_rows = max_rows;
        last.row_bytes = row_bytes;
        last.common_bytes = common_bytes;
        last.result_bytes = result_bytes;
        last.rows = rows;
        return rows;
    }
}

// 0 = done; 1 = a row left the kernel's range (re-run on the CPU); negative = unavailable or failed.
int tir_metal_unit_rows(int kind, const int32_t* x, uint32_t rows, uint32_t n, int64_t eps, int32_t* out) {
    @synchronized([NSObject class]) {
        if (ensure() != 1) return -1;
        @autoreleasepool {
            size_t count = (size_t)rows * (size_t)n;
            if (count == 0) return 0;
            int64_t params[3] = {kind, (int64_t)n, eps};
            int32_t flag = 0;
            NSUInteger lengths[] = {count * 4, count * 4, sizeof(params), sizeof(flag)};
            id<MTLHeap> heap = nil;
            int rc = admit(lengths, 4, &heap);
            if (rc) return rc;
            id<MTLBuffer> bx = buffer(heap, x, lengths[0]);
            id<MTLBuffer> bo = buffer(heap, NULL, lengths[1]);
            id<MTLBuffer> bp = buffer(heap, params, lengths[2]);
            id<MTLBuffer> bf = buffer(heap, &flag, lengths[3]);
            if (!bx || !bo || !bp || !bf) return -2;
            id<MTLCommandBuffer> cb = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            if (!enc) return -3;
            [enc setComputePipelineState:g_pipe];
            [enc setBuffer:bx offset:0 atIndex:0];
            [enc setBuffer:bo offset:0 atIndex:1];
            [enc setBuffer:bp offset:0 atIndex:2];
            [enc setBuffer:bf offset:0 atIndex:3];
            NSUInteger tg = 128; // a power of two, at most the 256 the kernel's scratch holds
            if (tg > g_pipe.maxTotalThreadsPerThreadgroup) tg = g_pipe.maxTotalThreadsPerThreadgroup;
            [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1) threadsPerThreadgroup:MTLSizeMake(tg, 1, 1)];
            [enc endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
            if (cb.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cb);
            if (*(int32_t*)bf.contents != 0) return 1;
            memcpy(out, bo.contents, count * 4);
            record_readback(count * 4);
            return 0;
        }
    }
}

// The gated delta rule's position: 0 = done, negative = unavailable or failed. `p` holds 5 + 12 * h words (see the kernel).
int tir_metal_gdn(const int32_t* s_now, const int32_t* k, const int32_t* v, const int32_t* q, const int64_t* p, uint32_t h, uint32_t dv,
                  uint32_t dk, int32_t* s_next, int32_t* out) {
    @synchronized([NSObject class]) {
        if (ensure() != 1) return -1;
        @autoreleasepool {
            size_t s_len = (size_t)h * dv * dk;
            if (s_len == 0) return 0;
            NSUInteger hd = (NSUInteger)h * dk * 4, hv = (NSUInteger)h * dv * 4;
            NSUInteger lengths[] = {s_len * 4, hd, hv, hd, s_len * 4, hv, (5 + 12 * (size_t)h) * 8};
            id<MTLHeap> heap = nil;
            int rc = admit(lengths, 7, &heap);
            if (rc) return rc;
            id<MTLBuffer> bs = buffer(heap, s_now, lengths[0]);
            id<MTLBuffer> bk = buffer(heap, k, lengths[1]);
            id<MTLBuffer> bv = buffer(heap, v, lengths[2]);
            id<MTLBuffer> bq = buffer(heap, q, lengths[3]);
            id<MTLBuffer> bn = buffer(heap, NULL, lengths[4]);
            id<MTLBuffer> bo = buffer(heap, NULL, lengths[5]);
            id<MTLBuffer> bp = buffer(heap, p, lengths[6]);
            if (!bs || !bk || !bv || !bq || !bn || !bo || !bp) return -2;
            id<MTLCommandBuffer> cb = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            if (!enc) return -3;
            [enc setComputePipelineState:g_pipe_gdn];
            [enc setBuffer:bs offset:0 atIndex:0];
            [enc setBuffer:bk offset:0 atIndex:1];
            [enc setBuffer:bv offset:0 atIndex:2];
            [enc setBuffer:bq offset:0 atIndex:3];
            [enc setBuffer:bn offset:0 atIndex:4];
            [enc setBuffer:bo offset:0 atIndex:5];
            [enc setBuffer:bp offset:0 atIndex:6];
            NSUInteger tg = 32;
            if (tg > g_pipe_gdn.maxTotalThreadsPerThreadgroup) tg = g_pipe_gdn.maxTotalThreadsPerThreadgroup;
            [enc dispatchThreads:MTLSizeMake((NSUInteger)h * dv, 1, 1) threadsPerThreadgroup:MTLSizeMake(tg, 1, 1)];
            [enc endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
            if (cb.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cb);
            memcpy(s_next, bn.contents, s_len * 4);
            memcpy(out, bo.contents, hv);
            record_readback(s_len * 4 + hv);
            return 0;
        }
    }
}

// The caller owns a dedicated anonymous mapping until the synchronous command returns.
// Bind only complete pages, reserving their device-visible extent alongside the heap.
static id<MTLBuffer> mapped_weight_buffer(const int8_t *weights, const NSUInteger lengths[3], NSUInteger bytes,
                                          uintptr_t job, const void *base, NSUInteger extent, NSUInteger *offset, BOOL *transient) {
    NSUInteger page = (NSUInteger)getpagesize();
    if (!g_budget || bytes < lengths[0] || bytes > g_budget || (uintptr_t)weights % page || bytes % page) return nil;
    NSUInteger scratch = heap_size(lengths + 1, 2);
    if (!scratch || scratch > g_budget - bytes) return nil;
    BOOL retain = job && base && extent && extent <= g_budget - scratch && extent <= g_device.maxBufferLength &&
                  extent % page == 0 && (uintptr_t)base % page == 0 && (uintptr_t)weights >= (uintptr_t)base &&
                  bytes <= extent && (uintptr_t)weights - (uintptr_t)base <= extent - bytes;
    NSValue *key = retain ? [NSValue valueWithPointer:base] : nil;
    if (job && g_registration_job && job != g_registration_job) forget_registrations();
    id<MTLBuffer> held = retain ? g_registrations[key] : nil;
    NSUInteger extra = bytes;
    if (retain) {
        *offset = (uintptr_t)weights - (uintptr_t)base;
        weights = base;
        bytes = extent;
        extra = held ? 0 : extent;
    }
    if (g_resident_reserved > g_budget - scratch - extra) {
        // Release our local reference too before admitting the replacement.
        held = nil;
        forget_registrations();
        extra = bytes;
    }
    if (g_gemv_heap.size > g_budget - g_resident_reserved - extra) release_gemv_buffers();
    if (held) {
        ++g_registration_hits;
        return held;
    }
    id<MTLBuffer> w = [g_device newBufferWithBytesNoCopy:(void *)weights length:bytes
                                               options:MTLResourceStorageModeShared deallocator:nil];
    if (!w || w.contents != weights || w.allocatedSize > bytes) return nil;
    g_peak_reserved = MAX(g_peak_reserved, g_gemv_heap.size + g_resident_reserved + bytes);
    g_peak_allocated = MAX(g_peak_allocated, g_gemv_heap.currentAllocatedSize + g_resident_allocated + w.allocatedSize);
    if (retain) {
        if (!g_registrations) g_registrations = [NSMutableDictionary new];
        g_registrations[key] = w;
        g_registration_job = job;
        g_resident_reserved += bytes;
        g_resident_allocated += w.allocatedSize;
    }
    *transient = !retain;
    return w;
}

// Temporary weight storage is capped by the caller's row tile. The command
// has finished before any shared allocation is read or released.
int tir_metal_gemv(const int8_t* weights, const int16_t* x, int64_t* out, uint32_t rows, uint32_t k, uintptr_t owner, size_t mapped_bytes, uintptr_t job, const void *base, size_t extent) {
    @synchronized([NSObject class]) {
        if (ensure() != 1 || !g_device.hasUnifiedMemory || !g_gemv || g_gemv.maxTotalThreadsPerThreadgroup < 64) return 1;
        @autoreleasepool {
            NSUInteger lengths[] = {(NSUInteger)rows * k, (NSUInteger)k * sizeof(*x), (NSUInteger)rows * sizeof(*out)};
            NSUInteger offset = 0;
            BOOL transient = NO;
            id<MTLBuffer> w = mapped_bytes ? mapped_weight_buffer(weights, lengths, mapped_bytes, job, base, extent, &offset, &transient) : nil;
            BOOL alias = w != nil;
            id<MTLBuffer> v, y;
            if (owner && owner == g_gemv_owner && (alias || lengths[0] <= g_weights.length) &&
                lengths[1] == g_activation.length && lengths[2] <= g_result.length) {
                v = g_activation;
                y = g_result;
                if (!alias) {
                    w = g_weights;
                    memcpy(w.contents, weights, lengths[0]);
                    g_host_copies_in += lengths[0];
                    g_gemv_weight_copies += lengths[0];
                }
                ++g_gemv_reuses;
            } else {
                id<MTLHeap> heap = nil;
                int rc = alias ? admit(lengths + 1, 2, &heap) : admit(lengths, 3, &heap);
                if (rc) return rc;
                if (!alias) {
                    w = buffer(heap, weights, lengths[0]);
                    if (w) g_gemv_weight_copies += lengths[0];
                }
                v = buffer(heap, x, lengths[1]);
                if (v) g_gemv_activation_copies += lengths[1];
                y = buffer(heap, NULL, lengths[2]);
                if (!w || !v || !y) return -2;
                if (owner && heap) {
                    g_gemv_heap = heap;
                    g_weights = alias ? nil : w;
                    g_activation = v;
                    g_result = y;
                    g_gemv_owner = owner;
                }
            }
            if (alias) {
                g_gemv_aliased_bytes += lengths[0];
                g_peak_reserved = MAX(g_peak_reserved, v.heap.size + g_resident_reserved + (transient ? w.length : 0));
                g_peak_allocated = MAX(g_peak_allocated, v.heap.currentAllocatedSize + g_resident_allocated + (transient ? w.allocatedSize : 0));
            }
            id<MTLCommandBuffer> cmd = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            if (!enc) return -3;
            [enc setComputePipelineState:g_gemv];
            [enc setBuffer:w offset:alias ? offset : 0 atIndex:0];
            [enc setBuffer:v offset:0 atIndex:1];
            [enc setBuffer:y offset:0 atIndex:2];
            [enc setBytes:&k length:sizeof(k) atIndex:3];
            [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (cmd.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cmd);
            memcpy(out, y.contents, lengths[2]);
            record_readback(lengths[2]);
            return 0;
        }
    }
}

// Charge the entire heap, including unused tail capacity for subsequent appends.
static int new_history_page(NSNumber *slot, uintptr_t job, NSUInteger bytes, NSUInteger capacity, TirHistoryPage **result) {
    id<MTLHeap> storage = nil;
    int rc = admit(&bytes, 1, &storage);
    if (rc) return rc;
    id<MTLBuffer> b = [storage newBufferWithLength:capacity options:MTLResourceStorageModeShared];
    if (!b) return -2;
    TirHistoryPage *page = [TirHistoryPage new];
    page.heap = storage;
    page.buffer = b;
    if (!g_history) g_history = [NSMutableDictionary new];
    g_history[slot] = page;
    g_registration_job = job;
    g_history_reserved += storage.size;
    g_resident_reserved += storage.size;
    g_resident_allocated += storage.currentAllocatedSize;
    g_peak_allocated = MAX(g_peak_allocated, g_resident_allocated);
    *result = page;
    return 0;
}

// A history page contains packed i16 values. The canonical host window remains
// authoritative across rollbacks, sliding windows and reuse of a scratch address.
static int history_buffers(const int16_t *src, const NSUInteger lengths[3], uintptr_t job, uint64_t key,
                           id<MTLHeap> *scratch, id<MTLBuffer> *history) {
    if (job && g_budget) {
        if (g_registration_job && g_registration_job != job) forget_registrations();
        NSNumber *slot = @(key);
        TirHistoryPage *page = g_history[slot];
        NSUInteger work = heap_size(lengths + 1, 2);
        if (page && page.buffer.length < lengths[0]) {
            g_resident_reserved -= page.heap.size;
            g_resident_allocated -= page.heap.currentAllocatedSize;
            g_history_reserved -= page.heap.size;
            [g_history removeObjectForKey:slot];
            page = nil;
        }
        // Keep room for both command buffers. Small histories grow by OS pages.
        if (work && work < g_budget && g_resident_reserved <= g_budget - work) {
            if (!page) {
                NSUInteger capacity = heap_size(lengths, 1);
                if (capacity && capacity <= g_budget - work - g_resident_reserved) {
                    int rc = new_history_page(slot, job, lengths[0], capacity, &page);
                    if (rc) return rc;
                }
            }
            if (page) {
                int rc = admit(lengths + 1, 2, scratch);
                if (rc) return rc;
                NSUInteger prefix = MIN(page.valid, lengths[0]);
                if (prefix && memcmp(page.buffer.contents, src, prefix)) prefix = 0;
                NSUInteger changed = lengths[0] - prefix;
                if (changed) memcpy((uint8_t *)page.buffer.contents + prefix, (const uint8_t *)src + prefix, changed);
                page.valid = lengths[0];
                g_history_reused += prefix;
                g_history_copies += changed;
                g_host_copies_in += changed;
                *history = page.buffer;
                return 0;
            }
        }
    }
    int rc = admit(lengths, 3, scratch);
    if (rc) return rc;
    *history = buffer(*scratch, src, lengths[0]);
    if (*history) g_history_copies += lengths[0];
    return *history ? 0 : -2;
}

// One packed K position tile, copied once across all queries. The host score
// rows have their original full-history stride, including for the final tile.
int tir_metal_scores(const int16_t *q, const int16_t *keys, int64_t *scores,
                     uint32_t width, uint32_t kv, uint32_t group, uint32_t positions, size_t stride, uintptr_t job, uint64_t key) {
    @synchronized([NSObject class]) {
        if (ensure() != 1 || !g_device.hasUnifiedMemory || !g_scores || g_scores.maxTotalThreadsPerThreadgroup < 32) return 1;
        @autoreleasepool {
            NSUInteger heads = (NSUInteger)kv * group;
            NSUInteger lengths[] = {(NSUInteger)positions * kv * width * sizeof(*keys), heads * width * sizeof(*q),
                                    heads * positions * sizeof(*scores)};
            id<MTLHeap> heap = nil;
            id<MTLBuffer> history = nil;
            int rc = history_buffers(keys, lengths, job, key, &heap, &history);
            if (rc) return rc;
            id<MTLBuffer> queries = buffer(heap, q, lengths[1]);
            id<MTLBuffer> out = buffer(heap, NULL, lengths[2]);
            if (!queries || !history || !out) return -2;
            id<MTLCommandBuffer> cmd = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            if (!enc) return -3;
            uint32_t shape[] = {width, kv, group, positions};
            [enc setComputePipelineState:g_scores];
            [enc setBuffer:queries offset:0 atIndex:0];
            [enc setBuffer:history offset:0 atIndex:1];
            [enc setBuffer:out offset:0 atIndex:2];
            [enc setBytes:shape length:sizeof(shape) atIndex:3];
            [enc dispatchThreadgroups:MTLSizeMake(positions, heads, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (cmd.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cmd);
            const int64_t *result = out.contents;
            for (NSUInteger head = 0; head < heads; ++head)
                memcpy(scores + head * stride, result + head * positions, positions * sizeof(*scores));
            record_readback(lengths[2]);
            return 0;
        }
    }
}

// P arrives as a view into [query_head, full_history]. Pack each head's tile
// directly into the admitted shared buffer; V is already contiguous in time.
int tir_metal_values(const int32_t *p, const int16_t *v, int64_t *out,
                     uint32_t width, uint32_t kv, uint32_t group, uint32_t positions, size_t stride, int accumulate, uintptr_t job, uint64_t key) {
    @synchronized([NSObject class]) {
        if (ensure() != 1 || !g_device.hasUnifiedMemory || !g_values || g_values.maxTotalThreadsPerThreadgroup < 256) return 1;
        @autoreleasepool {
            NSUInteger heads = (NSUInteger)kv * group, outputs = heads * width;
            NSUInteger lengths[] = {(NSUInteger)positions * kv * width * sizeof(*v), outputs * sizeof(*out),
                                    heads * positions * sizeof(*p)};
            id<MTLHeap> heap = nil;
            id<MTLBuffer> history = nil;
            int rc = history_buffers(v, lengths, job, key, &heap, &history);
            if (rc) return rc;
            id<MTLBuffer> result = buffer(heap, NULL, lengths[1]);
            id<MTLBuffer> probabilities = buffer(heap, NULL, lengths[2]);
            if (!history || !result || !probabilities) return -2;
            int32_t *packed = probabilities.contents;
            for (NSUInteger head = 0; head < heads; ++head)
                memcpy(packed + head * positions, p + head * stride, positions * sizeof(*p));
            g_host_copies_in += lengths[2];
            id<MTLCommandBuffer> cmd = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            if (!enc) return -3;
            uint32_t shape[] = {width, kv, group, positions};
            [enc setComputePipelineState:g_values];
            [enc setBuffer:probabilities offset:0 atIndex:0];
            [enc setBuffer:history offset:0 atIndex:1];
            [enc setBuffer:result offset:0 atIndex:2];
            [enc setBytes:shape length:sizeof(shape) atIndex:3];
            [enc dispatchThreadgroups:MTLSizeMake((width + 31) / 32, heads, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (cmd.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cmd);
            const int64_t *partial = result.contents;
            if (accumulate) {
                // The caller selected Fast64, so all partial sums fit i64.
                for (NSUInteger i = 0; i < outputs; ++i) out[i] += partial[i];
            } else {
                memcpy(out, partial, lengths[1]);
            }
            record_readback(lengths[1]);
            return 0;
        }
    }
}

int tir_metal_int_exp(const int32_t *input, int32_t *out, uint32_t count) {
    @synchronized([NSObject class]) {
        if (ensure() != 1 || !g_device.hasUnifiedMemory || !g_exp) return 1;
        @autoreleasepool {
            NSUInteger bytes = (NSUInteger)count * sizeof(*input);
            NSUInteger lengths[] = {bytes, bytes};
            id<MTLHeap> heap = nil;
            int rc = admit(lengths, 2, &heap);
            if (rc) return rc;
            id<MTLBuffer> src = buffer(heap, input, bytes);
            id<MTLBuffer> dst = buffer(heap, NULL, bytes);
            if (!src || !dst) return -2;
            id<MTLCommandBuffer> cmd = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            if (!enc) return -3;
            [enc setComputePipelineState:g_exp];
            [enc setBuffer:src offset:0 atIndex:0];
            [enc setBuffer:dst offset:0 atIndex:1];
            [enc dispatchThreads:MTLSizeMake(count, 1, 1) threadsPerThreadgroup:MTLSizeMake(g_exp.threadExecutionWidth, 1, 1)];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (cmd.status != MTLCommandBufferStatusCompleted) return -3;
            completed(cmd);
            memcpy(out, dst.contents, bytes);
            record_readback(bytes);
            return 0;
        }
    }
}
