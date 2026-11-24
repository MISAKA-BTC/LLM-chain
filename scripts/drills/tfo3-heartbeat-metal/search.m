// Persistent local Metal command queue. Input and output are little endian on Apple silicon.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdio.h>

static id<MTLComputePipelineState> pipeline(id<MTLDevice> gpu, id<MTLLibrary> lib, NSString *name) {
    NSError *error = nil;
    id<MTLComputePipelineState> p = [gpu newComputePipelineStateWithFunction:[lib newFunctionWithName:name] error:&error];
    if (!p) fprintf(stderr, "%s: %s\n", name.UTF8String, error.localizedDescription.UTF8String);
    return p;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 2) return 2;
        NSError *error = nil;
        id<MTLDevice> gpu = MTLCreateSystemDefaultDevice();
        NSString *source = [NSString stringWithContentsOfFile:@(argv[1]) encoding:NSUTF8StringEncoding error:&error];
        if (!gpu || !source) return 2;
        id<MTLLibrary> lib = [gpu newLibraryWithSource:source options:nil error:&error];
        if (!lib) {
            fprintf(stderr, "%s\n", error.localizedDescription.UTF8String);
            return 1;
        }
        id<MTLComputePipelineState> setup = pipeline(gpu, lib, @"prepare"), scan = pipeline(gpu, lib, @"search");
        if (!setup || !scan) return 1;
        id<MTLCommandQueue> queue = [gpu newCommandQueue];
        id<MTLBuffer> input = [gpu newBufferWithLength:656 options:MTLResourceStorageModeShared];
        id<MTLBuffer> winner = [gpu newBufferWithLength:4 options:MTLResourceStorageModeShared];
        id<MTLBuffer> sample = [gpu newBufferWithLength:64 options:MTLResourceStorageModeShared];
        uint64_t start;
        uint32_t count, workLog2;
        while (fread(&start, sizeof start, 1, stdin) == 1) @autoreleasepool {
            if (fread(&count, sizeof count, 1, stdin) != 1 || !count || count > (1u << 22) ||
                fread(&workLog2, sizeof workLog2, 1, stdin) != 1 || (workLog2 != 12 && workLog2 != 24) ||
                fread(input.contents, input.length, 1, stdin) != 1) return 2;
            *(uint32_t *)winner.contents = UINT32_MAX;
            id<MTLCommandBuffer> cmd = [queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            [enc setComputePipelineState:setup];
            [enc setBuffer:input offset:0 atIndex:0];
            [enc dispatchThreads:MTLSizeMake(1,1,1) threadsPerThreadgroup:MTLSizeMake(1,1,1)];
            [enc endEncoding];
            enc = [cmd computeCommandEncoder];
            [enc setComputePipelineState:scan];
            [enc setBuffer:input offset:0 atIndex:0];
            [enc setBytes:&start length:sizeof start atIndex:1];
            [enc setBuffer:winner offset:0 atIndex:2];
            [enc setBuffer:sample offset:0 atIndex:3];
            [enc setBytes:&workLog2 length:sizeof workLog2 atIndex:4];
            [enc dispatchThreads:MTLSizeMake(count,1,1) threadsPerThreadgroup:MTLSizeMake(MIN(count,scan.threadExecutionWidth),1,1)];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (cmd.status != MTLCommandBufferStatusCompleted) {
                fprintf(stderr, "%s\n", cmd.error.localizedDescription.UTF8String);
                return 1;
            }
            if (fwrite(winner.contents, 4, 1, stdout) != 1 || fwrite(sample.contents, 64, 1, stdout) != 1 || fflush(stdout)) return 1;
        }
        return ferror(stdin) != 0;
    }
}
