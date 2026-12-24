// Half-float conversions clang leaves to compiler-rt, which wasm32 toolchains rarely ship.
typedef union { float f; unsigned u; } bits;

__attribute__((weak)) float __extendhfsf2(unsigned short h) {
    unsigned sign = (h & 0x8000u) << 16, exp = (h >> 10) & 31, man = h & 1023;
    bits b;
    if (exp == 0) {
        b.f = (float)man * 0x1p-24f;
        b.u |= sign;
    } else {
        b.u = sign | ((exp == 31 ? 255 : exp + 112) << 23) | (man << 13);
    }
    return b.f;
}

__attribute__((weak)) unsigned short __truncsfhf2(float f) {
    bits b = { f };
    unsigned sign = (b.u >> 16) & 0x8000u, mag = b.u & 0x7fffffffu;
    if (mag > 0x7f800000u) return (unsigned short)(sign | 0x7e00u);
    if (mag >= 0x477ff000u) return (unsigned short)(sign | 0x7c00u);
    if (mag < 0x33000001u) return (unsigned short)sign;
    unsigned exp = mag >> 23, shift, man, out;
    if (exp < 113) {
        shift = 126 - exp;
        man = (mag & 0x7fffffu) | 0x800000u;
        out = man >> shift;
    } else {
        shift = 13;
        man = mag - (112u << 23);
        out = man >> 13;
    }
    unsigned rest = man & ((1u << shift) - 1), half = 1u << (shift - 1);
    if (rest > half || (rest == half && (out & 1))) out++;
    return (unsigned short)(sign | out);
}
