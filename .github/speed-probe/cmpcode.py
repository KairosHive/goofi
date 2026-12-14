# r16/S: compare the machine code of every function the node's objects define with the same
# function in today's library. Instructions are normalized: addresses, offsets and symbol
# targets are removed, so two functions are equal when only their place differs.
#
#   cmpcode.py <llvm-objdump> <library> <object dir> [-v]
#
# Prints `DIFF <n> lib / <m> obj instructions: <function>` for each function that differs, with a
# unified diff of a `process` function under -v, and one `SUMMARY` line.
import difflib, glob, re, subprocess, sys

dump, lib, objdir = sys.argv[1], sys.argv[2], sys.argv[3]
verbose = '-v' in sys.argv


def funcs(path):
    out = subprocess.run([dump, '-d', '--no-show-raw-insn', '-C', path], capture_output=True, text=True).stdout
    res, cur = {}, None
    for line in out.splitlines():
        m = re.match(r'^[0-9a-f]+ <(.*)>:$', line)
        if m:
            cur = re.sub(r' \(\.llvm\.\d+\)$', '', m.group(1))
            res[cur] = []
            continue
        m = re.match(r'^\s+[0-9a-f]+:\s+(.*)$', line)
        if m and cur:
            t = m.group(1).split(' <')[0]
            t = re.sub(r'//.*', '', t)
            # x86 (AT&T): `#` starts a comment. aarch64: `#` starts an immediate.
            if '%' in t:
                t = re.sub(r'#.*', '', t)
            t = re.sub(r'-?0x[0-9a-f]+', 'A', t)
            # An object holds 0 where a relocation goes: no displacement, or no page offset.
            t = re.sub(r'(?<![\w)])\(%rip\)', 'A(%rip)', t)
            t = re.sub(r'\[(\w+)\]', r'[\1, #A]', t)
            t = re.sub(r'\s+', ' ', t).strip()
            parts = t.split(' ', 1)
            if len(parts) == 2:
                parts[1] = re.sub(r'(?<![%\w])[0-9a-f]+\b', 'A', parts[1])
            res[cur].append(' '.join(parts))
    for v in res.values():
        while v and (v[-1].startswith(('nop', 'data16', 'xchg %ax,%ax', 'cs nopw', 'int3', 'udf', 'brk', '(bad)'))):
            v.pop()
    return res


L = funcs(lib)
O = {}
for f in sorted(glob.glob(objdir + '/*.o')):
    O.update(funcs(f))
if not L or not O:
    print(f'SUMMARY FAILED: {len(L)} functions in the library, {len(O)} in the objects')
    sys.exit(1)
same = diff = 0
for name, ins in sorted(O.items()):
    if name not in L:
        continue
    if L[name] == ins:
        same += 1
        continue
    diff += 1
    print(f'DIFF {len(L[name])} lib / {len(ins)} obj instructions: {name[:160]}')
    if verbose and '>::process' in name:
        for d in list(difflib.unified_diff(L[name], ins, 'lib', 'obj', n=0, lineterm=''))[2:60]:
            print('    ' + d)
print(f'SUMMARY {same} functions equal, {diff} differ, {len([n for n in O if n not in L])} only in the objects')
