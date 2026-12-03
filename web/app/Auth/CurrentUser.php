<?php

declare(strict_types=1);

namespace App\Auth;

use App\Models\User;
use Illuminate\Http\Request;

final class CurrentUser
{
    public static function of(Request $request): User
    {
        $user = $request->user();
        if (! $user instanceof User) {
            abort(404);
        }

        return $user;
    }

    public static function sessionId(Request $request): ?string
    {
        $id = $request->attributes->get(Middleware\EnsureSessionIsValid::ATTRIBUTE);

        return is_string($id) ? $id : null;
    }
}
