<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayWatcherEndpoint
{
    public const STATES = ['ok', 'benched', 'down'];

    /**
     * @param  'ok'|'benched'|'down'  $state
     */
    public function __construct(
        public string $name,
        public string $state,
        public ?string $lastError,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['name', 'state', 'last_error']);

        return new self($r->string('name', '/\A[ab](:[1-3])?\z/', 3), $r->enum('state', self::STATES), $r->nullableString('last_error', Reader::CODE, 64));
    }
}
