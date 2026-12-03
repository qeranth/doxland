<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Actor;
use App\Core\Data\Rank;
use App\Core\Ranks;
use App\Models\User;
use Illuminate\Http\Request;
use Throwable;

final class Me
{
    public static function rank(): ?string
    {
        $request = app(Request::class);
        if (! $request->hasSession() || ! $request->user() instanceof User) {
            return null;
        }
        try {
            return app(Ranks::class)->accountLimits($request->session(), Actor::fromRequest($request))->rank;
        } catch (Throwable) {
            return null;
        }
    }

    public static function premium(): bool
    {
        return in_array(self::rank(), Rank::PAID, true);
    }
}
