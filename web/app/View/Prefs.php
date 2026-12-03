<?php

declare(strict_types=1);

namespace App\View;

use App\Http\Middleware\StartSession;
use App\Models\User;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use Illuminate\Http\Request;

final class Prefs
{
    public static function forms(Request $request): bool
    {
        return $request->hasSession() && (! StartSession::isEphemeral($request) || StartSession::isGuest($request));
    }

    public static function shortcuts(Request $request, ?User $user): bool
    {
        $stored = $user?->getAttribute('shortcuts');

        return is_bool($stored) ? $stored : Shortcuts::fromCookie($request);
    }

    /**
     * @param  'rich'|'elite'|null  $rank
     * @return array{theme: string, themes: list<string>, shortcuts: bool}
     */
    public static function of(Request $request, ?User $user, ?string $rank): array
    {
        $stored = $user?->getAttribute('theme') ?? $request->cookies->get(Themes::cookieName(Themes::secure()));

        return [
            'theme' => Themes::effective($stored, $rank),
            'themes' => Themes::usable($rank),
            'shortcuts' => self::shortcuts($request, $user),
        ];
    }
}
