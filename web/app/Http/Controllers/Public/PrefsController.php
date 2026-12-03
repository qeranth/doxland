<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\ClientIp;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Ranks;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\CodePrefs;
use App\Support\Metrics;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\RateLimiter;

final class PrefsController extends Controller
{
    public const PER_MINUTE = 30;

    private const FLAGS = ['0', '1'];

    public function __construct(
        private readonly Ranks $ranks,
        private readonly Metrics $metrics,
    ) {}

    public function code(Request $request): RedirectResponse
    {
        $this->limit($request);
        $target = redirect()->to(LanguageController::safeReturnPath($request->request->get('return_to')), 303);
        $wrap = $request->request->get('wrap');
        $numbers = $request->request->get('numbers');
        if (! in_array($wrap, self::FLAGS, true) || ! in_array($numbers, self::FLAGS, true)) {
            return $target;
        }
        $this->metrics->increment('doxland_web_prefs_total', ['kind' => 'code']);

        return $target->withCookie((new CodePrefs($wrap === '1', $numbers === '1'))->cookie());
    }

    public function theme(Request $request): RedirectResponse|JsonResponse
    {
        $this->limit($request);
        $theme = Themes::parse($request->request->get('theme'));
        $user = $request->user();
        $rank = $user instanceof User ? $this->rank($request) : null;
        $allowed = $theme !== null && in_array($theme, Themes::usable($rank), true);
        if ($allowed && $user instanceof User && $user->theme !== $theme) {
            User::query()->whereKey($user->id)->update(['theme' => $theme]);
        }
        if ($allowed) {
            $this->metrics->increment('doxland_web_prefs_total', ['kind' => 'theme']);
        }
        $effective = $allowed ? $theme : Themes::effective($user instanceof User ? $user->theme : Themes::guestTheme($request), $rank);
        $response = $request->expectsJson()
            ? response()->json(['theme' => $effective, 'applied' => $allowed, 'themes' => Themes::usable($rank)])
            : redirect()->to(LanguageController::safeReturnPath($request->request->get('return_to')), 303);

        return $allowed && $theme !== null ? $response->withCookie(Themes::cookie($theme)) : $response;
    }

    public function keys(Request $request): RedirectResponse|JsonResponse
    {
        $this->limit($request);
        $on = Shortcuts::parse($request->request->get('keys'));
        $user = $request->user();
        if ($on !== null && $user instanceof User && $user->shortcuts !== $on) {
            User::query()->whereKey($user->id)->update(['shortcuts' => $on]);
        }
        if ($on !== null) {
            $this->metrics->increment('doxland_web_prefs_total', ['kind' => 'keys']);
        }
        $current = $on ?? ($user instanceof User ? $user->shortcuts : Shortcuts::fromCookie($request));
        $response = $request->expectsJson()
            ? response()->json(['shortcuts' => $current, 'applied' => $on !== null])
            : redirect()->to(LanguageController::safeReturnPath($request->request->get('return_to')), 303);

        return $on === null ? $response : $response->withCookie(Shortcuts::cookie($on));
    }

    /** @return 'rich'|'elite'|null */
    private function rank(Request $request): ?string
    {
        try {
            return $this->ranks->accountLimits($request->session(), Actor::fromRequest($request))->rank;
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }

    private function limit(Request $request): void
    {
        $key = 'prefs:'.ClientIp::hash($request);
        if (RateLimiter::hit($key, 60) > self::PER_MINUTE) {
            throw CoreFailure::tooManyRequests(RateLimiter::availableIn($key));
        }
    }
}
