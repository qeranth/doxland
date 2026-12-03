<?php

declare(strict_types=1);

namespace App\Auth;

use App\Seal\Tags;
use App\Support\Metrics;
use Illuminate\Support\Facades\DB;

final readonly class LoginLog
{
    public function __construct(
        private Metrics $metrics,
        private Tags $tags,
    ) {}

    public function record(string $username, ?string $userId, string $ipTagHex, LoginOutcome $outcome): void
    {
        if ($outcome === LoginOutcome::LegacyRequired) {
            return;
        }
        $typed = mb_substr($username, 0, 64);
        DB::insert(
            "INSERT INTO login_attempts (username_tag, user_id, ip_tag, outcome) VALUES (decode(?, 'hex'), ?, decode(?, 'hex'), ?)",
            [$typed === '' ? null : bin2hex($this->tags->username($typed)), $userId, $ipTagHex, $outcome->value],
        );
        $metric = match ($outcome) {
            LoginOutcome::TotpFailed, LoginOutcome::TotpSuccess, LoginOutcome::SecondFactorPasskey => 'doxland_web_twofactor_total',
            default => 'doxland_web_logins_total',
        };
        $this->metrics->increment($metric, ['outcome' => $outcome->value]);
    }

    /** @return array<string, int> */
    public function summary(string $userId): array
    {
        $rows = DB::select(
            <<<'SQL'
                SELECT outcome, count(*) AS n
                FROM login_attempts
                WHERE user_id = ? AND created_at > now() - interval '7 days'
                GROUP BY outcome
                ORDER BY outcome
                SQL,
            [$userId],
        );
        $summary = [];
        foreach ($rows as $row) {
            if (is_object($row) && is_string($row->outcome ?? null) && is_int($row->n ?? null)) {
                $summary[$row->outcome] = $row->n;
            }
        }

        return $summary;
    }
}
