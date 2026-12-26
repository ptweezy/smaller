"""shapes.py - variants of the loop for Arm's own cores: S words through CRC32X and V folded chunks per round, tSV; b at the end: the state goes over through memory"""
import os
s = open('src/checksum/crc_arm.rs').read()
i = s.index('mod both {'); k0 = s.rfind('\n}\n', i, s.index('mod folding {')) + 3
def body(S, V, mem):
    R = 8 * S + 16 * V; MIN = max(225, 16 * V + R + 17); H = MIN - 16 * V - R
    low = 'low(core::hint::black_box(s))' if mem else 'low(s)'
    end = {4: 'end(x)', 5: '{ let [a, b, c, d, e] = x; end([onto(a, T.chunks[2].load(), b), c, d, e]) }', 6: '{ let [a, b, c, d, e, f] = x; end([onto(a, T.chunks[1].load(), c), onto(b, T.chunks[1].load(), d), e, f]) }'}[V]
    return f'''mod both {{
    use super::*;

    pub(in super::super) const MIN: usize = {MIN};

    simd_fn! {{ Pmull = "neon,aes,crc";
    pub(in super::super) fn crc_pmull(crc: u32, data: &[u8]) -> u32 {{
        let (head, blocks) = data.split_at(data.len().wrapping_sub(MIN) % {R} + {H});
        let Some((b, rounds)) = blocks.split_first_chunk::<{16*V}>() else {{ return crc }};
        let s = chain(!crc, head);
        let b = b.as_chunks::<16>().0;
        let mut x = [{', '.join(f'load(&b[{i}])' for i in range(V))}];
        x[0] = veorq_u64(x[0], low(s));
        let k = vreinterpretq_u64_u8(load128(const {{ &keys::fold64(8 * {R}) }}));
        for r in rounds.as_chunks::<{R}>().0 {{
            let Some((a, b)) = r.split_first_chunk::<{8*S}>() else {{ return crc }};
            let mut s = 0;
            for w in a.as_chunks::<8>().0 {{
                s = __crc32d(s, u64::from_le_bytes(*w));
            }}
            for (x, c) in x.iter_mut().zip(b.as_chunks::<16>().0) {{
                *x = onto(*x, k, load(c));
            }}
            x[0] = veorq_u64(x[0], {low});
        }}
        {end}
    }} }}
}}
'''
for S, V in [(8, 4), (10, 4), (12, 4), (14, 4), (16, 4), (12, 5), (16, 5), (16, 6)]:
    for mem in (0, 1):
        n = f't{S}{V}' + 'b' * mem; os.makedirs(f'check/v/{n}', exist_ok=True)
        open(f'check/v/{n}/crc_arm.rs', 'w').write(s[:i] + body(S, V, mem) + s[k0:])
