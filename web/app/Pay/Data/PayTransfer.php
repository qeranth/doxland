<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayTransfer
{
    public const STATES = ['seen', 'final', 'orphaned', 'reversed', 'dust'];

    /** @param value-of<self::STATES> $state */
    public function __construct(
        public string $txid,
        public string $amount,
        public string $amountText,
        public string $state,
        public int $confirmations,
        public int $needed,
        public CarbonImmutable $firstSeenAt,
        public ?string $toAddress = null,
        public ?int $blockHeight = null,
        public ?string $blockHash = null,
        public ?CarbonImmutable $blockTime = null,
        public ?int $valueCents = null,
    ) {}

    public static function from(Reader $r, string $network, int $decimals, bool $admin): self
    {
        $r->require(['txid', 'amount', 'amount_text', 'state', 'confirmations', 'needed', 'first_seen_at']);
        $amount = $r->string('amount', Chains::POSITIVE_AMOUNT, 78);
        $amountText = $r->string('amount_text', Chains::AMOUNT_TEXT, 160);
        if ($amountText !== Chains::decimalText($amount, $decimals)) {
            $r->fail('amount_text');
        }
        $common = [
            $r->string('txid', Chains::txidPattern($network), 128),
            $amount,
            $amountText,
            $r->enum('state', self::STATES),
            $r->int('confirmations', 0, 100_000_000),
            $r->int('needed', 0, 100_000),
            $r->time('first_seen_at'),
        ];
        if (! $admin) {
            return new self(...$common);
        }
        $r->require(['to_address', 'block_height', 'block_hash', 'block_time', 'value_cents']);
        $height = $r->nullableInt('block_height', 0, PHP_INT_MAX);
        $hash = $r->nullableString('block_hash', '/\A[0-9A-Za-z_+\/=-]{32,128}\z/', 128);
        if (($height === null) !== ($hash === null)) {
            $r->fail('block_hash');
        }

        return new self(
            ...$common,
            toAddress: $r->string('to_address', Chains::addressPattern($network), 66),
            blockHeight: $height,
            blockHash: $hash,
            blockTime: $r->nullableTime('block_time'),
            valueCents: $r->nullableInt('value_cents', 0, 100_000_000_000),
        );
    }
}
