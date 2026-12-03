<?php

declare(strict_types=1);

namespace App\Auth;

final readonly class AuditVerification
{
    public function __construct(
        public bool $ok,
        public int $checked,
        public ?int $firstBadSeq,
    ) {}
}
