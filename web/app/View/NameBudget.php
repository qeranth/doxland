<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Http\Request;

final class NameBudget
{
    public const LIMIT = 12;

    public const KEY = 'doxland.names.animated';

    public static function spend(): bool
    {
        $request = app(Request::class);
        $used = $request->attributes->get(self::KEY, 0);
        $used = is_int($used) && $used >= 0 ? $used : self::LIMIT;
        $request->attributes->set(self::KEY, $used + 1);

        return $used < self::LIMIT;
    }
}
