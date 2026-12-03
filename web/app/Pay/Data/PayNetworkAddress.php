<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayNetworkAddress
{
    public const STATES = ['pending', 'active', 'retired'];

    public const INTEGRITY = ['ok', 'mac_mismatch', 'pin_mismatch', 'pin_missing'];

    /**
     * @param  'pending'|'active'|'retired'  $state
     * @param  'ok'|'mac_mismatch'|'pin_mismatch'|'pin_missing'  $integrity
     */
    public function __construct(
        public string $address,
        public string $fingerprint,
        public string $state,
        public ?CarbonImmutable $activatedAt,
        public string $integrity,
    ) {}

    public static function from(Reader $r, string $network): self
    {
        $r->require(['address', 'fingerprint', 'state', 'activated_at', 'integrity']);
        $state = $r->enum('state', self::STATES);
        $activatedAt = $r->nullableTime('activated_at');
        if (($state === 'pending') !== ($activatedAt === null)) {
            $r->fail('activated_at');
        }

        return new self(
            $r->string('address', Chains::addressPattern($network), 66),
            $r->string('fingerprint', Chains::FINGERPRINT, 19),
            $state,
            $activatedAt,
            $r->enum('integrity', self::INTEGRITY),
        );
    }
}
