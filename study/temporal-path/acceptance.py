#!/usr/bin/env python3
"""Literal-subset oracle and source/relocated native CLI acceptance."""
import hashlib
import itertools
from math import comb
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
MAIN = "study/temporal-path/main.rs"
PACKAGE = "study/temporal-path/package.py"
FILES = {
    MAIN, PACKAGE, "study/temporal-path/acceptance.py",
    "src/temporal_path_study.rs", "docs/research/temporal-path-study.md",
}

def text(events):
    return ",".join(":".join(map(str,e)) for e in events) or "-"

def enumerate_paths(events, source, target, hops):
    out = []
    for path in itertools.combinations(sorted(events), hops):
        label, last = source, -1
        for tick, a, b in path:
            if tick <= last or a != label:
                break
            label, last = b, tick
        else:
            if label == target:
                out.append(path)
    return out

def check(root, tmp):
    binary, tests = tmp / "temporal-study", tmp / "temporal-tests"
    subprocess.run(["rustc", "--edition=2021", "--test", str(root / MAIN), "-o", str(tests)], check=True)
    subprocess.run([str(tests)], check=True)
    subprocess.run(["rustc", "--edition=2021", str(root / MAIN), "-o", str(binary)], check=True)
    def cli(*args, input=None, reject=False):
        p = subprocess.run([str(binary), *map(str,args)], input=input, text=True,
                           capture_output=True, timeout=10)
        if reject:
            assert p.returncode == 2 and not p.stdout, p
        else:
            assert p.returncode == 0, p.stderr
        return p.stdout
    universe = [(0,0,1),(0,1,0),(1,1,0),(2,0,1),(2,1,0)]
    controls = populations = 0
    for mask in [0,1,3,7,12,16,24,31]:
        es = [e for i,e in enumerate(universe) if mask >> i & 1]
        for s,t in itertools.product(range(2), repeat=2):
            for h in range(4):
                paths = enumerate_paths(es, s, t, h)
                coefficients = [len(enumerate_paths(es,s,t,k)) for k in range(h+1)]
                result = cli("count",2,s,t,h,1536,text(es)).split()
                assert result[:2] == ["exact",str(len(es)*h)]
                assert list(map(int,result[2:])) == coefficients
                witness = cli("certify",2,s,t,h,text(es))
                assert list(map(int,cli("verify",input=witness).split())) == coefficients
                support = cli("support",2,s,t,h,text(es)).strip().splitlines()
                assert support == [f"{text([e])} {sum(e in p for p in paths)}" for e in es]
                for i,path in enumerate(paths):
                    assert cli("unrank",2,s,t,h,i,text(es)).strip() == text(path)
                    assert cli("rank",2,s,t,text(es),text(path)).strip() == str(i)
                    controls += 1
                assert cli("unrank",2,s,t,h,len(paths),text(es)).strip() == "none"
                populations += 1
    assert populations == 128
    assert controls == 39
    assert cli("count",2,0,0,2,3,"0:0:1,1:1:0").strip() == "unknown 4"
    witness = cli("certify",2,0,0,2,"0:0:1,1:1:0")
    lines = witness.splitlines()
    key, mass = lines[-1].split()
    lines[-1] = f"{key} {int(mass)+1}"
    cli("verify",input="\n".join(lines)+"\n",reject=True)
    cli("verify",input=witness+"\n",reject=True)
    cli("verify",input=witness[:-1],reject=True)
    cli("count",2,0,0,2,1536,"0:0:1,0:0:1",reject=True)
    # For the complete three-symbol, 16-tick family, the adjacency
    # eigenvalues 2,-1,-1 yield a closed oracle (not the native recurrence).
    hard = [(tick,a,b) for tick in range(16) for a in range(3) for b in range(3) if a != b]
    def walks(k,a,b):
        return (2**k + (2 if a == b else -1)*(-1)**k)//3
    expected = [comb(16,k)*walks(k,0,0) for k in range(17)]
    assert sum(expected) == 3**15 and expected[-1] == 21846
    hard_text = text(hard)
    exact = cli("count",3,0,0,16,1536,hard_text).split()
    assert exact[:2] == ["exact","1536"] and list(map(int,exact[2:])) == expected
    assert cli("count",3,0,0,16,1535,hard_text).strip() == "unknown 1536"
    receipt = cli("certify",3,0,0,16,hard_text)
    assert list(map(int,cli("verify",input=receipt).split())) == expected
    supports = cli("support",3,0,0,16,hard_text).splitlines()
    assert supports == [f"{text([(tick,a,b)])} {walks(tick,0,a)*walks(15-tick,b,0)}"
                        for tick,a,b in hard]
    for i in [0,1,10923,21844,21845]:
        path = cli("unrank",3,0,0,16,i,hard_text).strip()
        assert cli("rank",3,0,0,hard_text,path).strip() == str(i)
    assert cli("unrank",3,0,0,16,21846,hard_text).strip() == "none"
    print(f"[PASS] TEMPORAL-PATH-CLI {populations} literal populations, {controls} ordinal inverses; hard mass=21846, 96 closed-form supports")

def main():
    with tempfile.TemporaryDirectory(prefix="temporal-study-") as folder:
        tmp = Path(folder)
        a,b = tmp / "a.zip",tmp / "b.zip"
        for p in [a,b]:
            subprocess.run([sys.executable,str(ROOT/PACKAGE),str(p)],check=True)
        data=a.read_bytes()
        assert data==b.read_bytes()
        print("source ZIP sha256",hashlib.sha256(data).hexdigest(),"bytes",len(data))
        relocated=tmp/"relocated"
        relocated.mkdir()
        with ZipFile(a) as z:
            assert len(z.namelist())==len(FILES) and set(z.namelist())==FILES
            for name in z.namelist():
                target=relocated/name
                target.parent.mkdir(parents=True,exist_ok=True)
                target.write_bytes(z.read(name))
                assert target.read_bytes()==(ROOT/name).read_bytes()
        for root,name in [(ROOT,"source"),(relocated,"installed")]:
            w=tmp/name
            w.mkdir()
            check(root,w)

if __name__=="__main__":
    main()
