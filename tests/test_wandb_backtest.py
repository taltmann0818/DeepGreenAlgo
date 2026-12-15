"""Offline worker tests. Run from the checkout with python -m unittest discover -s tests."""
import copy
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from Research.wandb_backtest import candidate_dataset, log_backtest, replay, run_trial


class BacktestWorker(unittest.TestCase):
    def setUp(self):
        self.base = json.loads(Path("examples/backtest.json").read_text())
        self.rows = [
            dict(issuer_id=d["issuer_id"], at=d["at"], known_at=d["at"],
                 option_signal=-d["signals"][5]) for d in self.base["decisions"]
        ]

    def test_replaces_the_ledger_signal_and_preserves_inputs(self):
        original = copy.deepcopy(self.base)
        out = candidate_dataset(self.base, self.rows)
        self.assertEqual(original, self.base)
        for old, new, pred in zip(original["decisions"], out["decisions"], self.rows):
            self.assertEqual(old["signals"][:5], new["signals"][:5])
            self.assertEqual(new["signals"][5], pred["option_signal"])
            self.assertEqual(new["models"]["candidate"], pred["option_signal"])
        self.assertTrue(all("base_net" not in q for q in out["option_quotes"]))

    def test_fails_closed(self):
        for bad in (self.rows[:-1], self.rows * 2,
                    [dict(self.rows[0], known_at=10**12), *self.rows[1:]],
                    [dict(self.rows[0], option_signal=float("nan")), *self.rows[1:]]):
            with self.assertRaises(ValueError):
                candidate_dataset(self.base, bad)
        with self.assertRaises(ValueError):
            log_backtest(None, {"chronology": {"passed": False}}, "")

    def test_stale_handoff_stops_before_training_or_tracking(self):
        with tempfile.TemporaryDirectory() as tmp:
            plan = Path(tmp) / "plan.json"
            plan.write_text(json.dumps({"kind": "experiment", "proposal_sha256": "stale"}))
            with self.assertRaisesRegex(ValueError, "Review the current proposal"):
                run_trial(None, self.base, plan, __file__, {}, None, report_dir=tmp)

    @unittest.skipUnless(os.getenv("DEEPGREEN_TEST_BINARY"), "Set DEEPGREEN_TEST_BINARY for Rust")
    def test_candidate_can_change_both_ledgers(self):
        # This fixture mixes event scores with the forecast. Use opposite
        # extremes to force a change in the composite's contract direction.
        def simulate(score):
            rows = [dict(r, option_signal=score) for r in self.rows]
            report, _ = replay(os.environ["DEEPGREEN_TEST_BINARY"], self.base, rows, 0)
            return report

        up, down = simulate(1.0), simulate(-1.0)
        for ledger in ("capped_ledger", "uncapped_ledger"):
            self.assertNotEqual(up[ledger]["net_pnl_cents"], down[ledger]["net_pnl_cents"])
            self.assertNotEqual(up[ledger]["funnel"], down[ledger]["funnel"])

    @unittest.skipUnless(os.getenv("DEEPGREEN_TEST_BINARY"), "Set DEEPGREEN_TEST_BINARY for Rust + W&B")
    def test_offline_sdk_and_real_rust(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {
            "WANDB_MODE": "offline",
            "WANDB_DIR": tmp, "WANDB_DATA_DIR": tmp, "WANDB_CACHE_DIR": tmp,
            "WANDB_CONFIG_DIR": tmp, "WANDB_SILENT": "true",
        }):
            proposal = Path("Research/deepgreen_rl_posttraining_experiment_proposal.md")
            sha = hashlib.sha256(proposal.read_bytes()).hexdigest()
            plan = Path(tmp) / "plan.json"
            plan.write_text(json.dumps({"kind": "experiment", "proposal_sha256": sha}))

            def score(config, log):
                self.assertEqual(config["proposal_sha256"], sha)
                log({"fixture/forecasts": len(self.rows)})
                return self.rows

            def verify_log(run, report, digest):
                log_backtest(run, report, digest)
                self.assertEqual(run.summary["backtest/chronology_verified"], 1)
                self.assertEqual(run.summary["replay_sha256"], digest)
                self.assertEqual(run.summary["capped/combined_net_cents"],
                                 report["capped_ledger"]["net_pnl_cents"] - 123)
                self.assertEqual(run.summary["backtest/sensitivity"]["nrows"], 4)

            with patch("Research.wandb_backtest.log_backtest", side_effect=verify_log) as logged:
                path = run_trial(os.environ["DEEPGREEN_TEST_BINARY"], self.base, plan, proposal,
                                 {"study": "fixture", "research_expense_cents": 123}, score,
                                 env_file=".env.example", report_dir=tmp)
                logged.assert_called_once()
                self.assertTrue(json.loads(path.read_bytes())["chronology"]["passed"])
