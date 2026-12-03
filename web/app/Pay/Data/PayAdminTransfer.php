<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayAdminTransfer
{
    public const MATCHES = ['pending', 'matched', 'review', 'ignored'];

    /**
     * @param  value-of<PayTransfer::STATES>  $state
     * @param  'pending'|'matched'|'review'|'ignored'  $match
     * @param  list<PayReviewItem>  $reviewItems
     */
    public function __construct(
        public string $id,
        public string $network,
        public string $asset,
        public int $decimals,
        public string $txid,
        public string $position,
        public string $toAddress,
        public string $amount,
        public string $amountText,
        public string $state,
        public string $match,
        public int $confirmations,
        public int $needed,
        public ?int $blockHeight,
        public ?string $blockHash,
        public ?CarbonImmutable $blockTime,
        public CarbonImmutable $firstSeenAt,
        public ?CarbonImmutable $finalizedAt,
        public ?int $valueCents,
        public ?string $orderRef,
        public ?int $invoiceSeq,
        public ?string $memo = null,
        public ?string $reference = null,
        public array $reviewItems = [],
    ) {}

    public static function detail(Reader $r): self
    {
        $r->require(['transfer', 'review']);
        $t = self::from($r->object('transfer'));

        return new self(
            $t->id, $t->network, $t->asset, $t->decimals, $t->txid, $t->position, $t->toAddress, $t->amount, $t->amountText, $t->state,
            $t->match, $t->confirmations, $t->needed, $t->blockHeight, $t->blockHash, $t->blockTime, $t->firstSeenAt, $t->finalizedAt,
            $t->valueCents, $t->orderRef, $t->invoiceSeq, $t->memo, $t->reference,
            reviewItems: array_map(PayReviewItem::from(...), $r->objects('review', 50)),
        );
    }

    public static function from(Reader $r): self
    {
        $r->require(['id', 'network', 'asset', 'txid', 'position', 'to_address', 'memo', 'reference', 'amount', 'amount_text', 'state', 'match',
            'confirmations', 'needed', 'block_height', 'block_hash', 'block_time', 'first_seen_at', 'finalized_at', 'value_cents', 'order_ref']);
        $network = $r->enum('network', Chains::NETWORKS);
        $asset = $r->enum('asset', Chains::ASSETS);
        $decimals = Chains::decimals($network, $asset) ?? $r->fail('asset');
        $amount = $r->string('amount', Chains::POSITIVE_AMOUNT, 78);
        $amountText = $r->string('amount_text', Chains::AMOUNT_TEXT, 160);
        $height = $r->nullableInt('block_height', 0, PHP_INT_MAX);
        $hash = $r->nullableString('block_hash', '/\A[0-9A-Za-z_+\/=-]{32,128}\z/', 128);
        $state = $r->enum('state', PayTransfer::STATES);
        $finalizedAt = $r->nullableTime('finalized_at');
        $match = $r->enum('match', self::MATCHES);
        $orderRef = $r->nullableString('order_ref', Chains::REF, 16);
        $invoiceSeq = $r->has('invoice_seq') ? $r->nullableInt('invoice_seq', 1, 3) : null;
        if ($amountText !== Chains::decimalText($amount, $decimals) || ($height === null) !== ($hash === null)
            || in_array($state, ['final', 'reversed'], true) !== ($finalizedAt !== null)
            || ($match === 'matched' && $orderRef === null) || ($orderRef === null && $invoiceSeq !== null)) {
            $r->fail('transfer');
        }

        return new self(
            $r->string('id', Reader::UUID),
            $network,
            $asset,
            $decimals,
            $r->string('txid', Chains::txidPattern($network), 128),
            $r->string('position', '/\A[a-z]{2,4}:[0-9]{1,10}\z/', 15),
            $r->string('to_address', Chains::addressPattern($network), 66),
            $amount,
            $amountText,
            $state,
            $match,
            $r->int('confirmations', 0, 100_000_000),
            $r->int('needed', 0, 100_000),
            $height,
            $hash,
            $r->nullableTime('block_time'),
            $r->time('first_seen_at'),
            $finalizedAt,
            $r->nullableInt('value_cents', 0, 100_000_000_000),
            $orderRef,
            $invoiceSeq,
            $r->nullableText('memo', 256),
            $r->nullableString('reference', Chains::BASE58, 44),
        );
    }
}
