// Private testnet-12 heartbeat search. The node verifies the returned nonce.
#include <metal_stdlib>
using namespace metal;

constant ulong iv[] = {
    0x6a09e667f3bcc908ul, 0xbb67ae8584caa73bul, 0x3c6ef372fe94f82bul, 0xa54ff53a5f1d36f1ul,
    0x510e527fade682d1ul, 0x9b05688c2b3e6c1ful, 0x1f83d9abfb41bd6bul, 0x5be0cd19137e2179ul,
};
constant ulong l1_key_state[] = {
    0x8f068a6333f3d2b4ul, 0xd2f6996fde66df8ul, 0x24fb61191c0d704bul, 0x12252a41358d4860ul,
    0xd0194f5ce64d7b8dul, 0x8e718998820fd35dul, 0xda0ab996172c1d1ul, 0x3f9bf17245f09b46ul,
};
constant ulong final_key_state[] = {
    0xf29838abbc0c2d77ul, 0x197b732f3340c692ul, 0xf83e571b24997b93ul, 0x1f0f5a3ee73bbc4eul,
    0xd9bd3c3f49ae98e6ul, 0xf0f470afba3c1933ul, 0x4ac0edd096d491acul, 0x515d346452d7e73aul,
};
constant ulong rc[] = {
    0x1ul, 0x8082ul, 0x800000000000808aul, 0x8000000080008000ul,
    0x808bul, 0x80000001ul, 0x8000000080008081ul, 0x8000000000008009ul,
    0x8aul, 0x88ul, 0x80008009ul, 0x8000000aul,
    0x8000808bul, 0x800000000000008bul, 0x8000000000008089ul, 0x8000000000008003ul,
    0x8000000000008002ul, 0x8000000000000080ul, 0x800aul, 0x800000008000000aul,
    0x8000000080008081ul, 0x8000000000008080ul, 0x80000001ul, 0x8000000080008008ul,
};
constant uchar sigma[12][16] = {
    {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15},
    {14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3},
    {11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4},
    {7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8},
    {9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13},
    {2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9},
    {12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11},
    {13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10},
    {6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5},
    {10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0},
    {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15},
    {14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3},
};

inline ulong rol(ulong x, uint n) { return (x << n) | (x >> (64 - n)); }

inline void mix(thread ulong &a, thread ulong &b, thread ulong &c, thread ulong &d, ulong x, ulong y) {
    a += b + x;
    d = rol(d ^ a, 32);
    c += d;
    b = rol(b ^ c, 40);
    a += b + y;
    d = rol(d ^ a, 48);
    c += d;
    b = rol(b ^ c, 1);
}

inline void compress(thread ulong *h, thread ulong *m, uint count, bool last) {
    ulong v[16];
    for (uint i = 0; i < 8; i++) { v[i] = h[i]; v[8+i] = iv[i]; }
    v[12] ^= count;
    if (last) v[14] = ~v[14];
    #pragma clang loop unroll(full)
    for (uint r = 0; r < 12; r++) {
        for (uint i = 0; i < 4; i++)
            mix(v[i], v[i+4], v[i+8], v[i+12], m[sigma[r][2*i]], m[sigma[r][2*i+1]]);
        for (uint i = 0; i < 4; i++)
            mix(v[i], v[4+(i+1)%4], v[8+(i+2)%4], v[12+(i+3)%4], m[sigma[r][8+2*i]], m[sigma[r][9+2*i]]);
    }
    for (uint i = 0; i < 8; i++) h[i] ^= v[i] ^ v[i+8];
}

constant uint rotations[25] = {0,1,62,28,27,36,44,6,55,20,3,10,43,25,39,41,45,15,21,8,18,2,61,56,14};
inline void keccak(thread ulong *s) {
    for (uint r=0; r<24; r++) {
        ulong c[5], b[25];
        for (uint x=0; x<5; x++) c[x]=s[x]^s[5+x]^s[10+x]^s[15+x]^s[20+x];
        for (uint y=0; y<5; y++) for (uint x=0; x<5; x++) {
            uint i=x+5*y;
            ulong v=s[i]^c[(x+4)%5]^rol(c[(x+1)%5],1);
            b[y+5*((2*x+3*y)%5)] = i ? rol(v,rotations[i]) : v;
        }
        for (uint y=0; y<25; y+=5) for (uint x=0; x<5; x++)
            s[y+x]=b[y+x]^((~b[y+(x+1)%5]) & b[y+(x+2)%5]);
        s[0]^=rc[r];
    }
}

// Packed host input: layer-1 block, first SHA3 state, padded last SHA3 rate block,
// and the two finalizer blocks. Nonce and layer-1 digest slots start at zero.
kernel void search(constant ulong *input [[buffer(0)]], constant ulong &start [[buffer(1)]],
                   device atomic_uint *winner [[buffer(2)]], device ulong *sample [[buffer(3)]], constant uint &workLog2 [[buffer(4)]],
                   uint id [[thread_position_in_grid]]) {
    ulong n=start+id, h[8], m[16], s[25], final_blocks[32];
    for (uint i=0; i<8; i++) h[i]=l1_key_state[i];
    for (uint i=0; i<16; i++) m[i]=input[i];
    for (uint i=0; i<25; i++) s[i]=input[16+i];
    for (uint i=0; i<9; i++) s[i]^=input[41+i];
    for (uint i=0; i<32; i++) final_blocks[i]=input[50+i];
    thread uchar *nonce=(thread uchar *)&n;
    for (uint i=0; i<8; i++) {
        ((thread uchar *)m)[76+i]=nonce[i];
        ((thread uchar *)s)[31+i]^=nonce[i];
        ((thread uchar *)final_blocks)[89+i]=nonce[i];
    }
    compress(h,m,212,true);
    keccak(s);
    for (uint i=0; i<64; i++) {
        ((thread uchar *)final_blocks)[99+i]=((thread uchar *)h)[i];
        ((thread uchar *)final_blocks)[163+i]=((thread uchar *)s)[i];
    }
    for (uint i=0; i<8; i++) h[i]=final_key_state[i];
    compress(h,final_blocks,256,false);
    compress(h,final_blocks+16,355,true);
    if (id==0) for (uint i=0; i<8; i++) sample[i]=h[i];
    if ((h[7] >> (64-workLog2))==0) atomic_fetch_min_explicit(winner,id,memory_order_relaxed);
}

kernel void prepare(device ulong *input [[buffer(0)]]) {
    ulong s[25];
    for (uint i=0; i<25; i++) s[i]=input[16+i];
    keccak(s);
    for (uint i=0; i<25; i++) input[16+i]=s[i];
}
