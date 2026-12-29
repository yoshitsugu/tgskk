#!/usr/bin/env python3
"""Fail when most of the independently measured performance reports regressed."""
import argparse
import json
import os
from pathlib import Path
import statistics


def combine(reports, expected):
    if len(reports) != expected:
        raise ValueError(f'Expected {expected} performance reports, found {len(reports)}')
    metrics = {}
    for name in reports[0]['metrics']:
        results = [report['metrics'][name] for report in reports]
        regressed_reports = sum(result['regressed'] for result in results)
        metrics[name] = {
            'ratios': [result['median_ratio'] for result in results],
            'regressed_reports': regressed_reports,
            'regressed': regressed_reports * 2 > expected,
        }
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--expected', type=int, required=True)
    parser.add_argument('reports', type=Path, nargs='+')
    args = parser.parse_args()
    metrics = combine([json.loads(path.read_text(encoding='utf-8')) for path in args.reports],
                      args.expected)
    regressions = [name for name, result in metrics.items() if result['regressed']]
    summary = ['| Metric | Median ratio | Ratio per runner | Regressed runners |',
               '| --- | ---: | --- | ---: |']
    for name, result in metrics.items():
        ratios = ', '.join(f'{ratio:.2f}x' for ratio in result['ratios'])
        summary.append(f'| {name} | {statistics.median(result["ratios"]):.2f}x | {ratios} '
                       f'| {result["regressed_reports"]}/{args.expected} |')
    summary.append('\nRegressions: ' + (', '.join(regressions) or 'none'))
    text = '\n'.join(summary) + '\n'
    print(text)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as stream:
            stream.write(text)
    if regressions:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
