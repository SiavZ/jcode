#!/usr/bin/env python3
# Purpose: Build exhaustive ranking tests from live policy modules and challenge them with the old parser.
# Invariants: Preserve production function bodies and require the legacy parser to reach its named failing assertion.
# Outbound module/file tree:
# verification/model_routing/check.py
# ├── crates/jcode-base/src/auth/lifecycle/frontier.rs
# ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
# ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
# ├── crates/jcode-base/src/auth/model_routing_policy.rs
# ├── crates/jcode-provider-core/src/model_id.rs
# ├── crates/jcode-provider-core/src/models/offline.rs
# ├── external: argparse [test]
# ├── external: hashlib [test]
# ├── external: json [test]
# ├── external: justrust [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: re [test]
# ├── external: rustc [test]
# ├── external: shutil [test]
# ├── external: subprocess [test]
# ├── external: tempfile [test]
# ├── verification/model_routing/catalogs.rs
# ├── verification/model_routing/legacy_parser.rs
# └── verification/model_routing/version_kani.rs
# Inbound consuming file tree:
# verification/model_routing/check.py
# └── verification/model_routing/test_check.py
"""Exhaust finite catalogs against verbatim production Rust policy."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
AUTH = ROOT / 'crates/jcode-base/src/auth'
RANKING = AUTH / 'lifecycle/ranking.rs'
FRONTIER = AUTH / 'lifecycle/frontier.rs'
PREFERENCES = AUTH / 'lifecycle/preferences.rs'
ROUTING = AUTH / 'model_routing_policy.rs'
CATALOGS = ROOT / 'crates/jcode-provider-core/src/models/offline.rs'


def function(source, name):
    """Extract one top-level item, retaining its body byte-for-byte."""
    match = re.search(r'^(?:pub(?:\(super\))? )?fn ' + re.escape(name) + r'\(', source, re.M)
    if not match:
        raise ValueError(f'missing production function: {name}')
    start = match.start()
    # Top-level closing braces are column zero in this source. Do not count
    # braces inside comments, strings, closures or format expressions.
    end = re.search(r'^}', source[match.end():], re.M)
    if not end:
        raise ValueError(f'missing closing brace: {name}')
    return source[start:match.end() + end.end()] + '\n'


def assemble(legacy=False):
    # Both production modules are dependency-free and can be embedded verbatim.
    model_id = ROOT / 'crates/jcode-provider-core/src/model_id.rs'
    source = f'''#![allow(dead_code)]
mod jcode_provider_core {{ pub mod model_id {{
{model_id.read_text()}
}} }}
mod provider {{
{CATALOGS.read_text()}
}}
#[derive(Default)] struct AuthActivationResult {{ provider_id: Option<String> }}
struct ModelRoute {{ model: String, provider: String, api_method: String,
 available: bool, detail: String, usage: Option<()>, cheapness: Option<()>, catalog_metadata: Option<()> }}
// Inputs are canonical provider ids. Alias/auth normalization is outside this proof.
fn normalized_auth_provider_id(id: Option<&str>) -> Option<&str> {{ id }}
'''
    # Keep production module boundaries and exclude only the separate frontier test suite.
    frontier = FRONTIER.read_text().rstrip().removesuffix('#[cfg(test)]\nmod tests;')
    source += f'''
mod model_routing_policy {{
{ROUTING.read_text()}
}}
mod preferences {{
{PREFERENCES.read_text()}
use crate::jcode_provider_core;
}}
mod frontier {{
{frontier}
pub(super) const TEST_TIERS: &[&str] = NON_FLAGSHIP_TIER_WORDS;
}}
use frontier::{{newest_frontier_release, TEST_TIERS as NON_FLAGSHIP_TIER_WORDS}};
use preferences::{{preferred_model_rank, provider_preferred_model_orders}};
'''
    source += function(RANKING.read_text(), 'ranked_flagship_for_provider')
    if legacy:
        # Replace ONLY the parser with its original pre-fix production body.
        original = Path(__file__).with_name('legacy_parser.rs').read_text()
        current_parser = function(source, 'parse_frontier_version_for_family')
        source = source.replace(current_parser.rstrip(),
                                function(original, 'parse_frontier_version_for_family').rstrip(), 1)
    source += (Path(__file__).with_name('catalogs.rs')).read_text()
    source += '\n#[test] fn exhaustive_production_policy() { main(); }\n'
    return source


def run_native(project, runner):
    """Use hosted justrust by default, standalone rustc only when explicit."""
    if runner == 'justrust':
        return subprocess.run(
            ['justrust', 'test', '--manifest-path', 'Cargo.toml', '--release', '--', '--nocapture'],
            cwd=project, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if runner != 'rustc':
        raise ValueError(f'unknown proof runner: {runner}')
    binary = project.resolve() / 'policy-tests'
    compile_run = subprocess.run(
        ['rustc', '--test', '--edition=2024', '-O', 'src/main.rs', '-o', str(binary)],
        cwd=project, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if compile_run.returncode:
        return compile_run
    test_run = subprocess.run([str(binary), '--nocapture'], cwd=project, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return subprocess.CompletedProcess(test_run.args, test_run.returncode,
                                       compile_run.stdout + test_run.stdout)


def validate_results(outcomes, production_log, legacy_log, kani=False):
    """Infrastructure failures and missing assertions are never proof evidence."""
    if outcomes['production'] != 0 or outcomes['legacy-parser'] not in (1, 101):
        raise SystemExit('expected production success and legacy-parser semantic rejection')
    if kani and outcomes.get('kani') != 0:
        raise SystemExit('Kani proof did not pass')
    if not re.search(r'PASS: [1-9][0-9]* ordered catalog/tier checks', production_log):
        raise SystemExit('production test did not report completed exhaustive checks')
    if not all(marker in legacy_log for marker in (
            'NAMED_PROFILE_REGRESSION', 'panicked at', 'exhaustive_production_policy',
            'test result: FAILED.')):
        raise SystemExit('negative control did not reach its semantic assertion')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--artifacts', type=Path)
    parser.add_argument('--kani', action='store_true', help='also symbolically verify bounded production version ordering')
    parser.add_argument('--runner', choices=('justrust', 'rustc'), default='justrust',
                        help='hosted justrust by default; explicit rustc is standalone dependency-free CI mode')
    args = parser.parse_args()
    if args.kani and args.runner != 'justrust':
        parser.error('--kani uses the hosted justrust runner, not standalone rustc CI mode')
    # Hosted mirroring excludes gitignored paths and cannot mirror an external
    # standalone crate. Stage small sources in the checkout, then move retained
    # artifacts to scratch once every remote invocation has finished.
    artifact_parent = ROOT / 'verification/model_routing/.staging'
    artifact_parent.mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix='run-', dir=artifact_parent))
    destination = args.artifacts or Path(tempfile.mkdtemp(
        prefix='model-routing-', dir=os.environ.get('JCODE_SCRATCH_DIR')))
    destination = destination.resolve()
    destination.mkdir(parents=True, exist_ok=True)
    source = assemble()
    outcomes = {}
    for name, text in [('production', source), ('legacy-parser', assemble(legacy=True))]:
        project = root / name
        (project / 'src').mkdir(parents=True, exist_ok=True)
        (project / 'Cargo.toml').write_text(
            '[package]\nname="model-routing-proof"\nversion="0.0.0"\nedition="2024"\n[workspace]\n')
        (project / 'src/main.rs').write_text(text)
        run = run_native(project, args.runner)
        (root / f'{name}.log').write_text(run.stdout)
        print(f'=== {name} ===\n{run.stdout}', flush=True)
        outcomes[name] = run.returncode
    if args.kani:
        project = root / 'kani'
        (project / 'src').mkdir(parents=True, exist_ok=True)
        (project / 'Cargo.toml').write_text(
            '[package]\nname="model-routing-kani"\nversion="0.0.0"\nedition="2024"\n[workspace]\n')
        harness = Path(__file__).with_name('version_kani.rs')
        (project / 'src/lib.rs').write_text(
            function(FRONTIER.read_text(), 'version_cmp') + harness.read_text())
        command = ['justrust', 'verify', '--lib']
        run = subprocess.run(command, cwd=project, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        (root / 'kani.log').write_text(run.stdout)
        print(f'=== kani ===\n{run.stdout}', flush=True)
        outcomes['kani'] = run.returncode
    for artifact in root.iterdir():
        target = destination / artifact.name
        if target.exists():
            raise SystemExit(f'refusing to overwrite retained artifact: {target}')
        shutil.move(str(artifact), str(target))
    root.rmdir()
    root = destination
    policy = b'\0'.join(path.read_bytes() for path in (RANKING, FRONTIER, PREFERENCES, ROUTING))
    report = {'policy_sha256': hashlib.sha256(policy).hexdigest(),
              'generated_source_sha256': hashlib.sha256(source.encode()).hexdigest(),
              'runner': args.runner, 'exit_codes': outcomes, 'artifacts': str(root)}
    (root / 'summary.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report, indent=2))
    validate_results(outcomes, (root / 'production.log').read_text(),
                     (root / 'legacy-parser.log').read_text(), kani=args.kani)


if __name__ == '__main__':
    main()
