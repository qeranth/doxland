<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayNetworkAsset
{
    public function __construct(
        public string $code,
        public bool $enabled,
        public ?string $contract,
    ) {}

    public static function from(Reader $r, string $network): self
    {
        $r->require(['code', 'enabled', 'contract']);
        $code = $r->enum('code', Chains::ASSETS);
        if (! Chains::pair($network, $code)) {
            $r->fail('code');
        }

        return new self($code, $r->bool('enabled'), $r->nullableString('contract', '/\A[0-9A-Za-z:_-]{32,66}\z/', 66));
    }
}
