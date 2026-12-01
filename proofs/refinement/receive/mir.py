"""Fail-closed adapter for one reviewed Rust MIR destruction boundary.

The adapter checks *every* statement and call in the selected body, and the
three source-defined helpers on the successful path. It lowers values used by
the live-count and RefCell tests, not just an unlabelled control-flow graph.

The finite reviewed instruction mapping is a stated translation trust boundary.
It is not a proof of a general Rust-to-Lean compiler. Prelude drainage and
execution after the first actor destruction call are separate proof obligations.
"""
from __future__ import annotations

import json
import re
from collections import deque
from pathlib import Path

HERE = Path(__file__).resolve().parent


def require(value, message):
    if not value:
        raise ValueError(message)


def functions(raw: str):
    return [m[0] for m in re.finditer(r'^fn [^\n]+\{\n.*?^\}', raw, re.M | re.S)]


def blocks(body: str):
    return {int(number): dict(cleanup=bool(cleanup),
        lines=[line.strip() for line in code.strip().splitlines()])
        for number, cleanup, code in re.findall(
            r'^    bb(\d+)( \(cleanup\))?: \{\n(.*?)^    \}', body, re.M | re.S)}


def normal_target(line: str):
    match = re.search(r'\[return: bb(\d+),', line)
    require(match is not None, ('missing normal call continuation', line))
    return int(match[1])


def branch_targets(line: str):
    match = re.fullmatch(r'switchInt\(move _(?:6|9)\) -> \[0: bb(\d+), otherwise: bb(\d+)\];', line)
    require(match is not None, ('unexpected decision register or branch', line))
    return int(match[1]), int(match[2])


def extract(raw: str, *, reviewed=None):
    spec = reviewed or json.loads((HERE / 'source-spec.json').read_text())
    # rustfmt and source edits can move a definition. Keep its source path,
    # qualified name and complete instruction sequence; discard only its span.
    def without_spans(value):
        return re.sub(r'(src/[\w./-]+\.rs):\d+:\d+(?:: \d+:\d+)?', r'\1', value)

    bodies = functions(raw)
    selected = {}
    for key, row in spec['functions'].items():
        found = [body for body in bodies if without_spans(body.splitlines()[0]) == without_spans(row['signature'])]
        require(len(found) == 1, ('unique reviewed MIR body', key, len(found)))
        actual = blocks(found[0])
        expected = {int(k): v for k, v in row['blocks'].items()}
        require(set(actual) == set(expected), ('complete block inventory', key))
        for number, wanted in expected.items():
            got = actual[number]
            require(got['cleanup'] == wanted['cleanup'], ('cleanup classification', key, number))
            require(len(got['lines']) == len(wanted['lines']), ('complete statement count', key, number))
            for index, (line, original) in enumerate(zip(got['lines'], wanted['lines'])):
                # Permit changed targets at the two decisions so they can be
                # lowered and rejected by the semantic certificate, rather
                # than relying on a whole-body digest to recognize the proof.
                if key == 'closing' and number in (4, 7) and index == len(got['lines']) - 1:
                    require(re.sub(r'\bbb\d+\b', 'bb#', line) ==
                        re.sub(r'\bbb\d+\b', 'bb#', original),
                        ('decision must read the reviewed value', number))
                    branch_targets(line)
                else:
                    require(without_spans(line) == without_spans(original), ('unreviewed instruction', key, number, index, line))
        selected[key] = dict(body=found[0], blocks=actual)

    graph = selected['closing']['blocks']
    require(set(graph) == set(range(25)), 'all ClosingViews blocks accounted for')
    live_zero, live_nonzero = branch_targets(graph[4]['lines'][-1])
    borrow_ok, borrow_error = branch_targets(graph[7]['lines'][-1])
    program = [('stop',)] * 25
    # Cut immediately before the actual live-count read, after any interrupted
    # drain has returned. The State projection takes those actual current values.
    for pc in (3, 6, 9, 11, 12, 13, 14, 15, 16):
        program[pc] = ('next', normal_target(graph[pc]['lines'][-1]))
    program[4] = ('liveBranch', live_zero, live_nonzero)
    program[5] = ('probe', normal_target(graph[5]['lines'][-1]))
    program[7] = ('errorBranch', borrow_error, borrow_ok)
    for pc in (8, 10):
        program[pc] = ('releaseProbe', normal_target(graph[pc]['lines'][-1]))
    program[17] = ('actorDrop',)
    # Nodes 0..2 are outside the entry cut. Nodes 18..24 are beyond the first
    # actorDrop, normal return or an unwind exit. They are *not* frame steps.
    return dict(start=3, program=program, selected=selected,
        cut_before=[0, 1, 2], cut_after=list(range(18, 25)))


def successor(program, position):
    pc, zero, free, phase = position
    if not 0 <= pc < len(program):
        return []
    kind, *args = program[pc]
    if kind == 'liveBranch':
        return [(args[0] if zero else args[1], zero, free, phase)]
    if kind == 'probe':
        if phase != 'fresh':
            return []
        return [(args[0], zero, False, 'ok' if free else 'error')]
    if kind == 'errorBranch':
        if phase == 'error':
            return [(args[0], zero, free, phase)]
        if phase == 'ok':
            return [(args[1], zero, free, phase)]
        return []
    if kind == 'releaseProbe':
        if phase == 'ok':
            return [(args[0], zero, True, 'releasedOk')]
        if phase == 'error':
            return [(args[0], zero, free, 'releasedError')]
        return []
    if kind == 'next':
        return [(args[0], zero, free, phase)]
    if kind == 'choose':
        return [(target, zero, free, phase) for target in args[0]]
    require(kind in ('actorDrop', 'stop'), ('unknown instruction', kind))
    return []


def certificate(image):
    initial = [(image['start'], zero, free, 'fresh')
        for zero in (False, True) for free in (False, True)]
    reached, pending = set(initial), deque(initial)
    while pending:
        for target in successor(image['program'], pending.popleft()):
            if target not in reached:
                reached.add(target)
                pending.append(target)
    return sorted(reached)


def lean_image(image, *, module='Hibana.RetentionImage'):
    def instruction(op):
        kind, *args = op
        if kind == 'choose':
            return '.choose [' + ', '.join(map(str, args[0])) + ']'
        return '.' + kind + ((' ' + ' '.join(map(str, args))) if args else '')
    def config(row):
        pc, zero, free, phase = row
        return f'⟨{pc}, {str(zero).lower()}, {str(free).lower()}, .{phase}⟩'
    rows = certificate(image)
    return '\n'.join([
        'import Retention', f'namespace {module}', 'open Hibana.ActorRetention',
        'def program : List Instr := [',
        ',\n'.join('  ' + instruction(op) for op in image['program']), ']',
        'def start : Nat := ' + str(image['start']),
        'def certificate : List AbstractConfig := [',
        ',\n'.join('  ' + config(row) for row in rows), ']',
        'theorem checked : verify program start certificate = true := by decide',
        f'end {module}', ''])


if __name__ == '__main__':
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mir', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.write_text(lean_image(extract(args.mir.read_text())))
