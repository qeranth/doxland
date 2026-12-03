<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayGrant
{
    public const KINDS = ['purchase', 'upgrade', 'admin'];

    public const REVOKE_KINDS = ['refund', 'reversal', 'admin', 'erase'];

    /**
     * @param  'rich'|'elite'  $rank
     * @param  'purchase'|'upgrade'|'admin'  $kind
     * @param  'refund'|'reversal'|'admin'|'erase'|null  $revokeKind
     */
    public function __construct(
        public string $id,
        public string $rank,
        public string $kind,
        public ?string $orderRef,
        public CarbonImmutable $grantedAt,
        public ?CarbonImmutable $revokedAt,
        public ?string $revokeKind,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'rank', 'kind', 'order_ref', 'granted_at', 'revoked_at', 'revoke_kind']);
        $rank = $r->enum('rank', PayOrder::RANKS);
        $kind = $r->enum('kind', self::KINDS);
        $orderRef = $r->nullableString('order_ref', Chains::REF, 16);
        $revokedAt = $r->nullableTime('revoked_at');
        $revokeKind = $r->nullableEnum('revoke_kind', self::REVOKE_KINDS);
        if (($kind === 'admin') !== ($orderRef === null) || ($kind === 'upgrade' && $rank !== 'elite') || ($revokedAt === null) !== ($revokeKind === null)) {
            $r->fail('grant');
        }

        return new self($r->string('id', Reader::UUID), $rank, $kind, $orderRef, $r->time('granted_at'), $revokedAt, $revokeKind);
    }
}
