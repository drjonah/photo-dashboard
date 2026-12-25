import argparse
from pathlib import Path

from .db import HOME
from .server import main

p = argparse.ArgumentParser(prog="photocleanup", description="Clear photos off any number of drives.")
p.add_argument("--port", type=int, default=8765)
p.add_argument("--no-open", action="store_true", help="don't open the browser")
p.add_argument("--sample", action="store_true", help="use made-up photos on two pretend drives")
a = p.parse_args()
home = HOME
if a.sample:
    from .sample import build
    repo = Path(__file__).resolve().parent.parent
    home = repo / "sample-data"
    build(repo / "sample", home)
main(home, a.port, a.sample, not a.no_open)
