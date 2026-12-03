<?php

declare(strict_types=1);

namespace App\Auth;

enum TwoFactorState: string
{
    case Off = 'off';
    case Pending = 'pending';
    case On = 'on';
}
