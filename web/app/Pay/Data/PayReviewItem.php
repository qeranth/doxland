<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayReviewItem
{
    public const KINDS = ['underpaid', 'overpaid', 'late', 'wrong_asset', 'wrong_amount', 'unmatched', 'ambiguous', 'account_closed',
        'superseded', 'disputed', 'unattributed', 'post_final_reorg', 'large', 'claim', 'stars_external_refund'];

    public const STATES = ['open', 'waiting_customer', 'resolved', 'auto'];

    public const RESOLUTIONS = ['credit_order', 'to_credit', 'accept_shortfall', 'refunded', 'ignored', 'reversed', 'dismissed',
        'auto_credit', 'remainder_paid', 'auto_fulfilled'];

    public const ACTIONS = ['credit_order', 'to_credit', 'accept_shortfall', 'refunded', 'ignored', 'dismissed'];

    public const ALLOWED = [
        'underpaid' => ['accept_shortfall', 'to_credit', 'refunded'],
        'overpaid' => ['refunded', 'dismissed'],
        'late' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'large' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'wrong_asset' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'wrong_amount' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'unmatched' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'ambiguous' => ['credit_order', 'to_credit', 'refunded', 'ignored'],
        'account_closed' => ['refunded', 'ignored'],
        'unattributed' => ['to_credit', 'refunded', 'ignored'],
        'disputed' => ['dismissed'],
        'post_final_reorg' => ['dismissed'],
        'superseded' => ['dismissed'],
        'claim' => ['dismissed'],
        'stars_external_refund' => ['dismissed'],
    ];

    /**
     * @param  value-of<self::KINDS>  $kind
     * @param  value-of<self::STATES>  $state
     * @param  array<string, string|int|bool|null>  $details
     * @param  list<PayReviewSuggestion>  $suggestions
     * @param  list<value-of<self::ACTIONS>>  $allowed
     * @param  value-of<self::RESOLUTIONS>|null  $resolution
     */
    public function __construct(
        public string $id,
        public string $kind,
        public string $state,
        public CarbonImmutable $createdAt,
        public ?PayAdminTransfer $transfer,
        public ?PayOrder $order,
        public ?PayStarsPayment $starsPayment,
        public array $details,
        public array $suggestions,
        public array $allowed,
        public ?string $resolution,
        public ?CarbonImmutable $resolvedAt,
        public ?string $resolvedBy,
        public ?string $resolutionReason,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'kind', 'state', 'created_at', 'transfer', 'order', 'stars_payment', 'details', 'suggestions', 'allowed',
            'resolution', 'resolved_at', 'resolved_by', 'resolution_reason']);
        $kind = $r->enum('kind', self::KINDS);
        $state = $r->enum('state', self::STATES);
        $transfer = $r->nullableObject('transfer');
        $order = $r->nullableObject('order');
        $payment = $r->nullableObject('stars_payment');
        $allowed = $r->enumList('allowed', self::ACTIONS, 6);
        $resolution = $r->nullableEnum('resolution', self::RESOLUTIONS);
        $resolvedAt = $r->nullableTime('resolved_at');
        $live = $state === 'open' || $state === 'waiting_customer';
        if (($transfer === null && $order === null && $payment === null)
            || $live === ($resolution !== null) || $live === ($resolvedAt !== null)
            || array_diff($allowed, self::ALLOWED[$kind]) !== [] || (! $live && $allowed !== [])) {
            $r->fail('review');
        }

        return new self(
            $r->string('id', Reader::UUID),
            $kind,
            $state,
            $r->time('created_at'),
            $transfer === null ? null : PayAdminTransfer::from($transfer),
            $order === null ? null : PayOrder::from($order, true),
            $payment === null ? null : PayStarsPayment::from($payment),
            $r->scalars('details', 32),
            array_map(PayReviewSuggestion::from(...), $r->objects('suggestions', 5)),
            $allowed,
            $resolution,
            $resolvedAt,
            $r->nullableString('resolved_by', Reader::UUID, 36),
            $r->nullableText('resolution_reason', 500),
        );
    }

    public function isLive(): bool
    {
        return $this->state === 'open' || $this->state === 'waiting_customer';
    }
}
