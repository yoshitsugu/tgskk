import contextlib
import copy
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).parents[1] / f'{name}.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


PERF = load('check-performance')
SUMMARY = load('summarize-performance')
METRIC = 'input_ai_many_candidates_keys_p50_us'
TAIL = 'input_ai_many_candidates_keys_p99_us'


class PerformanceComparison(unittest.TestCase):
    def setUp(self):
        self.baseline = [{name: 100.0 for name in PERF.INPUT_METRICS | PERF.SCORING_METRICS}
                         for _ in range(7)]
        self.candidate = copy.deepcopy(self.baseline)

    def compare(self):
        return PERF.compare(self.baseline, self.candidate)

    def test_identical_results_pass_and_report_the_pair_ratio(self):
        results = self.compare()
        self.assertTrue(all(not result['regressed'] for result in results.values()))
        self.assertTrue(all(result['median_ratio'] == 1 for result in results.values()))

    def test_detects_repeated_slowdown_in_the_input_path_and_scorer(self):
        for name in (METRIC, 'worker_eight_p50_us'):
            for row in self.candidate[:5]:
                row[name] = 126.0
            self.assertTrue(self.compare()[name]['regressed'])

    def test_transient_outliers_and_shared_runner_slowdowns_do_not_fail(self):
        for index, row in enumerate(self.baseline):
            row[METRIC] *= index + 1
            self.candidate[index][METRIC] = row[METRIC]
        for row in self.candidate[:4]:
            row[METRIC] *= 10
        self.assertFalse(self.compare()[METRIC]['regressed'])

    def test_tail_threshold_and_tiny_absolute_changes_are_distinct(self):
        for old, new in zip(self.baseline, self.candidate):
            old[METRIC], new[METRIC] = 0.5, 0.9
            new[TAIL] = 149.0
        self.assertFalse(self.compare()[METRIC]['regressed'])
        self.assertFalse(self.compare()[TAIL]['regressed'])
        for new in self.candidate:
            new[TAIL] = 151.0
        self.assertTrue(self.compare()[TAIL]['regressed'])

    def test_rejects_missing_rounds_metrics_nonfinite_and_zero_samples(self):
        with self.assertRaises(ValueError):
            PERF.compare(self.baseline[:6], self.candidate[:6])
        for invalid in (0, -1, float('nan'), float('inf'), True, '100'):
            changed = copy.deepcopy(self.candidate)
            changed[0][METRIC] = invalid
            with self.assertRaises(ValueError):
                PERF.compare(self.baseline, changed)
        changed = copy.deepcopy(self.candidate)
        del changed[0][METRIC]
        with self.assertRaises(ValueError):
            PERF.compare(self.baseline, changed)
        with self.assertRaises(ValueError):
            PERF.compare(self.baseline, self.candidate[:-1])

    def run_main(self, directory, candidate, *flags):
        def check_output(command, **_):
            if command[0] in ('rustc', 'g++'):
                return 'version\n'
            if command[0].endswith('candidate'):
                return candidate
            return json.dumps({name: 100.0 for name in PERF.INPUT_METRICS})

        output = Path(directory) / 'comparison.json'
        output.unlink(missing_ok=True)
        arguments = ['check-performance.py', '--baseline-input', 'baseline',
                     '--candidate-input', 'candidate', '--baseline-worker', 'worker',
                     '--candidate-worker', 'worker', '--model', 'model',
                     '--baseline-revision', 'base', '--candidate-revision', 'head',
                     '--output', str(output), *flags]
        scoring = {name: 100.0 for name in PERF.SCORING_METRICS}
        environment = {name: value for name, value in os.environ.items()
                       if name != 'GITHUB_STEP_SUMMARY'}
        with mock.patch.object(PERF.subprocess, 'check_output', check_output), \
                mock.patch.object(PERF, 'scoring_metrics', return_value=scoring), \
                mock.patch.object(sys, 'argv', arguments), \
                mock.patch.dict(os.environ, environment, clear=True), \
                contextlib.redirect_stdout(io.StringIO()):
            PERF.main()
        return json.loads(output.read_text(encoding='utf-8'))

    def test_report_only_keeps_regressions_but_not_measurement_errors_quiet(self):
        slow = json.dumps({name: 200.0 for name in PERF.INPUT_METRICS})
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(SystemExit) as failure:
                self.run_main(directory, slow)
            self.assertEqual(failure.exception.code, 1)
            report = self.run_main(directory, slow, '--report-only')
            self.assertEqual(set(report['regressions']), PERF.INPUT_METRICS)
            with self.assertRaises(ValueError):
                self.run_main(directory, '{}', '--report-only')


class PerformanceSummary(unittest.TestCase):
    def reports(self, regressed, total=5):
        return [{'metrics': {name: {'median_ratio': 1.3 if slow else 1.0, 'regressed': slow}
                             for name, slow in ((METRIC, index < regressed), (TAIL, False))}}
                for index in range(total)]

    def test_only_a_majority_of_runners_fails_a_metric(self):
        for regressed, expected in ((0, False), (2, False), (3, True), (5, True)):
            with self.subTest(regressed=regressed):
                metrics = SUMMARY.combine(self.reports(regressed), 5)
                self.assertEqual(metrics[METRIC]['regressed'], expected)
                self.assertEqual(metrics[METRIC]['regressed_reports'], regressed)
                self.assertFalse(metrics[TAIL]['regressed'])

    def test_regressions_in_different_metrics_are_not_added_together(self):
        reports = self.reports(2)
        for report in reports[2:4]:
            report['metrics'][TAIL]['regressed'] = True
        self.assertFalse(any(result['regressed']
                             for result in SUMMARY.combine(reports, 5).values()))

    def test_rejects_missing_reports(self):
        with self.assertRaises(ValueError):
            SUMMARY.combine(self.reports(0, 4), 5)

    def test_exit_status_follows_the_majority(self):
        script = Path(__file__).parents[1] / 'summarize-performance.py'
        for regressed, status, message in ((2, 0, 'Regressions: none'),
                                           (3, 1, f'Regressions: {METRIC}')):
            with self.subTest(regressed=regressed), tempfile.TemporaryDirectory() as directory:
                paths = []
                for index, report in enumerate(self.reports(regressed)):
                    path = Path(directory) / f'{index}.json'
                    path.write_text(json.dumps(report), encoding='utf-8')
                    paths.append(str(path))
                result = subprocess.run([sys.executable, str(script), '--expected', '5', *paths],
                                        env={}, capture_output=True, text=True)
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertIn(message, result.stdout)


if __name__ == '__main__':
    unittest.main()
