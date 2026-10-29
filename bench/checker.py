"""Times `skate check` on a generated project, to watch how the checker's
cost grows as it learns more of the language.

    make bench-checker [FILES=300] [RUNS=10]

The project is written to bench/.work/checker/: FILES files of types,
functions with defaults, lambdas and imports between files, all valid
Skate. The time includes starting the program and reading and parsing
the files, so it's an upper bound on what the language server spends
re-analysing the project after an edit.
"""

import os
import shutil
import statistics
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WORK = os.path.join(ROOT, "bench", ".work", "checker")


def file_text(i: int) -> str:
    imports = []
    if i > 0:
        imports.append(f"import lib.m{i - 1} [Item{i - 1}, total{i - 1}];")
    text = "\n".join(imports) + f"""

export type Item{i} = {{ id: integer, name: string, price: decimal, tags: string[], parent: Item{i} | null }};
type Summary{i} = {{ count: integer, label: string, cheapest: decimal | null }};

export constant total{i} = (items: Item{i}[], extra: decimal = 0.0): decimal => {{
    mutable sum: decimal = extra;
    mutable index = 0;
    while (index < 10) {{
        index += 1;
        sum = sum + 1.5;
    }}
    return sum;
}};

constant describe{i} = (item: Item{i}, prefix: string = 'item'): string => {{
    constant label = (item.price > 100.0) ? 'expensive' : 'cheap';
    constant name = item.name;
    return label;
}};

constant summarise{i} = (items: Item{i}[], fallback: string): Summary{i} => {{
    constant count = 3;
    constant pick = (n: integer): integer => n * 2 + count;
    constant doubled = apply{i}(count, pick);
    return Summary{i}({{ count: doubled, label: fallback, cheapest: null }});
}};

constant apply{i} = (value: integer, step: (n: integer) => integer): integer => step(value);

constant make{i} = (id: integer, name: string): Item{i} => Item{i}({{ id, name, price: 9.99, tags: ['a', 'b'], parent: null }});
"""
    if i > 0:
        text += f"""
constant chain{i} = (items: Item{i - 1}[]): decimal => total{i - 1}(items, extra = 2.5);
"""
    return text


def generate(files: int) -> None:
    shutil.rmtree(WORK, ignore_errors=True)
    os.makedirs(os.path.join(WORK, "src", "lib"))
    with open(os.path.join(WORK, "skate.toml"), "w") as f:
        f.write("[project]\n")
    for i in range(files):
        with open(os.path.join(WORK, "src", "lib", f"m{i}.sk8"), "w") as f:
            f.write(file_text(i))
    last = files - 1
    with open(os.path.join(WORK, "src", "index.sk8"), "w") as f:
        f.write(f"import lib.m{last} [Item{last}];\n\n"
                f"constant start = (item: Item{last}): string => item.name;\n")


def main() -> int:
    files = int(os.environ.get("FILES", "300"))
    runs = int(os.environ.get("RUNS", "10"))
    subprocess.run(["cargo", "build", "--quiet", "--release", "-p", "skate-check"],
                   cwd=ROOT, check=True)
    generate(files)
    program = os.path.join(ROOT, "target", "release", "skate-check")
    command = [program, "--quiet", os.path.join(WORK, "src")]
    first = subprocess.run(command, capture_output=True, text=True)
    if first.returncode != 0:
        print(first.stdout + first.stderr, file=sys.stderr)
        print("the generated project has errors; fix the generator", file=sys.stderr)
        return 1
    times = []
    for _ in range(runs):
        start = time.perf_counter()
        subprocess.run(command, check=True)
        times.append(time.perf_counter() - start)
    lines = sum(file_text(i).count("\n") for i in range(files))
    print(f"skate check, {files} files ({lines} lines): "
          f"median {statistics.median(times) * 1000:.0f} ms, "
          f"fastest {min(times) * 1000:.0f} ms over {runs} runs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
