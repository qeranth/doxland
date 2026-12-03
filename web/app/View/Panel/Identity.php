<?php

declare(strict_types=1);

namespace App\View\Panel;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Ranks;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;

final readonly class Identity
{
    /** @param 'rich'|'elite'|null $rank */
    private function __construct(
        public string $username,
        public ?string $rank,
        public CarbonImmutable $joined,
        public bool $staff,
    ) {}

    public static function of(Request $request): ?self
    {
        $user = $request->hasSession() ? $request->user() : null;
        if (! $user instanceof User) {
            return null;
        }

        return new self($user->username, self::rank($request), $user->created_at, $user->isStaff());
    }

    /** @return 'rich'|'elite'|null */
    private static function rank(Request $request): ?string
    {
        try {
            return app(Ranks::class)->accountLimits($request->session(), Actor::fromRequest($request))->rank;
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }
}
