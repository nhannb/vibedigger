# Recorded answers

These scripts run SoulSync's own rule functions and save what they answer. The Rust versions must
answer the same. The files go to `tests/golden/` and are committed, so tests need no Python.

To record again, from outside this folder:

```sh
git clone https://github.com/Nezreka/SoulSync soulsync
git -C soulsync checkout 5e12af46f6702b626c5a21c7747998b7c69a2f1b
uv venv -p 3.11 venv && uv pip install -p venv/bin/python -r soulsync/requirements.txt
PYTHONPATH=$PWD/soulsync venv/bin/python path/to/vibedigger/tools/golden/record.py
```

Use Python 3.11, which SoulSync ships with. Other versions know other Unicode characters. Running
it twice gives identical files.

- `pairs.py` and `cases.py` make up inputs from a fixed random seed.
- `captured_inputs.jsonl` holds inputs that SoulSync's own tests use. `capture_plugin.py` is the
  pytest plugin that saved them: `CAPTURE_OUT=out python -m pytest -p capture_plugin <test files>`.
- `adapters.py` lists every recorded rule. Each line of an answer file has the rule's name (`fn`),
  its arguments (`in`) and its answer (`out`). `ratio.jsonl` has `[a, b, ratio]`.
