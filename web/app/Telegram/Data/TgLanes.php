<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;

final readonly class TgLanes
{
    public function __construct(
        public int $payment,
        public int $interactive,
        public int $background,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['payment', 'interactive', 'background']);

        return new self($r->int('payment'), $r->int('interactive'), $r->int('background'));
    }
}
