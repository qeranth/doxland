<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayInvoice
{
    public const STATES = ['open', 'confirming', 'paid', 'partial', 'expired', 'cancelled'];

    /**
     * @param  value-of<self::STATES>  $state
     * @param  list<PayTransfer>  $transfers
     */
    public function __construct(
        public int $seq,
        public string $network,
        public string $asset,
        public int $decimals,
        public string $address,
        public string $amount,
        public string $amountText,
        public int $dueCents,
        public ?string $tonComment,
        public ?string $solReference,
        public ?string $paymentUri,
        public string $state,
        public CarbonImmutable $createdAt,
        public CarbonImmutable $expiresAt,
        public int $secondsLeft,
        public array $transfers,
    ) {}

    public static function from(Reader $r, bool $admin = false): self
    {
        $r->require(['seq', 'network', 'asset', 'decimals', 'address', 'amount', 'amount_text', 'due_cents', 'ton_comment',
            'sol_reference', 'payment_uri', 'state', 'created_at', 'expires_at', 'seconds_left', 'transfers']);
        $network = $r->enum('network', Chains::NETWORKS);
        $asset = $r->enum('asset', Chains::ASSETS);
        if (! Chains::pair($network, $asset)) {
            $r->fail('asset');
        }
        $decimals = $r->int('decimals', 0, 18);
        if ($decimals !== Chains::decimals($network, $asset)) {
            $r->fail('decimals');
        }
        $address = $r->string('address', Chains::addressPattern($network), 66);
        $amount = $r->string('amount', Chains::POSITIVE_AMOUNT, 78);
        $amountText = $r->string('amount_text', Chains::AMOUNT_TEXT, 160);
        if ($amountText !== Chains::decimalText($amount, $decimals)) {
            $r->fail('amount_text');
        }
        $comment = $r->nullableString('ton_comment', Chains::TON_COMMENT, 18);
        $reference = $r->nullableString('sol_reference', Chains::BASE58, 44);
        if (($network === 'ton') !== ($comment !== null) || ($network === 'solana') !== ($reference !== null)) {
            $r->fail('ton_comment');
        }
        $state = $r->enum('state', self::STATES);
        $uri = self::uri($r, $network, $address, $comment, $state === 'open' || $state === 'confirming');
        $createdAt = $r->time('created_at');
        $expiresAt = $r->time('expires_at');
        if (! $expiresAt->greaterThan($createdAt)) {
            $r->fail('expires_at');
        }
        $transfers = array_map(
            static fn (Reader $item): PayTransfer => PayTransfer::from($item, $network, $decimals, $admin),
            $r->objects('transfers', 50),
        );

        return new self(
            $r->int('seq', 1, 3),
            $network,
            $asset,
            $decimals,
            $address,
            $amount,
            $amountText,
            $r->int('due_cents', 1, 1_000_000),
            $comment,
            $reference,
            $uri,
            $state,
            $createdAt,
            $expiresAt,
            $r->int('seconds_left', 0, 86_400),
            $transfers,
        );
    }

    public function isLive(): bool
    {
        return $this->state === 'open' || $this->state === 'confirming';
    }

    private static function uri(Reader $r, string $network, string $address, ?string $comment, bool $live): ?string
    {
        $prefix = $live ? Chains::uriPrefix($network) : null;
        $uri = $r->nullableString('payment_uri', null, Chains::URI_MAX);
        if ($prefix === null || $uri === null) {
            if (($prefix === null) !== ($uri === null)) {
                $r->fail('payment_uri');
            }

            return null;
        }
        $allowed = preg_match('#\A[A-Za-z0-9:/?&=@._~%+-]{1,512}\z#', $uri) === 1;
        $target = in_array($network, Chains::EVM, true) ? str_starts_with($uri, 'ethereum:0x') : str_starts_with($uri, $prefix.$address.'?');
        if (! $allowed || ! str_starts_with($uri, $prefix) || ! $target || ($comment !== null && ! str_contains($uri, 'text='.$comment))) {
            $r->fail('payment_uri');
        }

        return $uri;
    }
}
