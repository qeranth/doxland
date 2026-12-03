<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;

final readonly class TgScopes
{
    public function __construct(
        public int $channel,
        public int $private,
        public int $probe,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['channel', 'private', 'probe']);

        return new self($r->int('channel'), $r->int('private'), $r->int('probe'));
    }
}
