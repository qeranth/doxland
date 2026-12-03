<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayAsset
{
    public function __construct(
        public string $code,
        public int $decimals,
        public bool $enabled,
        public int $minCents,
        public int $confirmMinutes,
    ) {}

    public static function from(Reader $r, string $network): self
    {
        $r->require(['code', 'decimals', 'enabled', 'min_cents', 'confirm_minutes']);
        $code = $r->enum('code', Chains::ASSETS);
        $decimals = $r->int('decimals', 0, 18);
        if (Chains::decimals($network, $code) !== $decimals) {
            $r->fail('decimals');
        }

        return new self($code, $decimals, $r->bool('enabled'), $r->int('min_cents', 1, 100_000), $r->int('confirm_minutes', 0, 1440));
    }
}
