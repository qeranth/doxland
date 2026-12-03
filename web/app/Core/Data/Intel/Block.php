<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

interface Block
{
    public function from(): int;

    public function to(): int;
}
