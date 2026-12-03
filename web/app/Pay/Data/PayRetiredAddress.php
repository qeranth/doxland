<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayRetiredAddress
{
    /** @param 'ok'|'mac_mismatch'|'pin_mismatch'|'pin_missing' $integrity */
    public function __construct(
        public ?string $address,
        public string $fingerprint,
        public ?CarbonImmutable $retiredAt,
        public ?CarbonImmutable $watchUntil,
        public string $integrity,
    ) {}

    public static function from(Reader $r, string $network): self
    {
        $r->require(['address', 'fingerprint', 'retired_at', 'watch_until', 'integrity']);

        return new self(
            $r->nullableString('address', Chains::addressPattern($network), 66),
            $r->string('fingerprint', Chains::FINGERPRINT, 19),
            $r->nullableTime('retired_at'),
            $r->nullableTime('watch_until'),
            $r->enum('integrity', PayNetworkAddress::INTEGRITY),
        );
    }
}
