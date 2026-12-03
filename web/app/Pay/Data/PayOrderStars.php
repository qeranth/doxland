<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayOrderStars
{
    public const LINK_STATES = ['ready', 'pending', 'failed'];

    /** @param 'ready'|'pending'|'failed' $linkState */
    public function __construct(
        public int $stars,
        public ?string $link,
        public string $linkState,
    ) {}

    public static function from(Reader $r, bool $payable): self
    {
        $r->require(['stars', 'link', 'link_state']);
        $link = $r->nullableString('link', Chains::TG_LINK, 208);
        $state = $r->enum('link_state', self::LINK_STATES);
        if ($payable ? ($state === 'ready') !== ($link !== null) : $link !== null) {
            $r->fail('link');
        }

        return new self($r->int('stars', 1, 1_000_000), $link, $state);
    }
}
