<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class BulkResult
{
    public const ACTIONS = [
        'paste.hide', 'paste.remove', 'paste.restore', 'paste.purge', 'comment.hide',
        'report.resolve', 'report.dismiss', 'flag.confirm', 'flag.dismiss',
    ];

    public const OUTCOMES = ['applied', 'would_apply', 'skipped'];

    public const CODES = ['invalid_transition', 'not_found', 'gone', 'forbidden', 'deadline'];

    public const MAX_TARGETS = 100;

    /** @param list<array{target: string, outcome: 'applied'|'would_apply'|'skipped', code: string|null}> $results */
    public function __construct(
        public string $bulkId,
        public string $action,
        public bool $dryRun,
        public array $results,
        public int $applied,
        public int $skipped,
    ) {}

    /**
     * @param  array<array-key, mixed>  $data
     * @param  list<string>  $targets
     */
    public static function fromArray(array $data, string $action, bool $dryRun, array $targets): self
    {
        if (Json::string($data, 'action', null, 32) !== $action || Json::bool($data, 'dry_run') !== $dryRun) {
            throw CoreUnavailable::malformed('action');
        }
        $items = Json::list($data, 'results');
        if (count($items) !== count($targets)) {
            throw CoreUnavailable::malformed('results');
        }
        $results = [];
        $applied = 0;
        $skipped = 0;
        foreach ($items as $index => $item) {
            $entry = Json::asObject($item, 'result');
            $target = Json::string($entry, 'target', null, 36);
            $outcome = Json::enum($entry, 'outcome', self::OUTCOMES);
            $code = Json::nullableEnum($entry, 'code', self::CODES);
            if ($target !== $targets[$index] || ($outcome === 'skipped') !== ($code !== null)
                || ($dryRun && $outcome === 'applied') || (! $dryRun && $outcome === 'would_apply')) {
                throw CoreUnavailable::malformed('result');
            }
            $outcome === 'skipped' ? $skipped++ : $applied++;
            $results[] = ['target' => $target, 'outcome' => $outcome, 'code' => $code];
        }
        if (Json::int($data, 'applied', 0, self::MAX_TARGETS) !== $applied || Json::int($data, 'skipped', 0, self::MAX_TARGETS) !== $skipped) {
            throw CoreUnavailable::malformed('counts');
        }

        return new self(Json::string($data, 'bulk_id', Json::UUID), $action, $dryRun, $results, $applied, $skipped);
    }
}
