<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\ClientIp;
use App\Core\CoreFailure;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\I18n\LocaleCookie;
use App\Support\I18n\Locales;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\RateLimiter;
use Illuminate\View\View;

final class LanguageController extends Controller
{
    public const PER_MINUTE = 30;

    public function __construct(private readonly Locales $locales) {}

    public static function safeReturnPath(mixed $value): string
    {
        if (! is_string($value) || mb_strlen($value, '8bit') > 2000) {
            return '/';
        }
        if (preg_match('#\A/[A-Za-z0-9._~%!$&\'()*+,;=:@-][A-Za-z0-9._~%!$&\'()*+,;=:@/-]*\z#', $value) !== 1 || str_contains($value, '//')) {
            return '/';
        }

        return $value;
    }

    public function show(): View
    {
        return view('pages.language', [
            'locales' => $this->locales->all(),
            'current' => $this->locales->get(app()->getLocale()),
        ]);
    }

    public function update(Request $request): RedirectResponse
    {
        $key = 'language:'.ClientIp::hash($request);
        if (RateLimiter::hit($key, 60) > self::PER_MINUTE) {
            throw CoreFailure::tooManyRequests(RateLimiter::availableIn($key));
        }

        $target = redirect()->to(self::safeReturnPath($request->request->get('return_to')), 303);
        $locale = $this->locales->find($request->request->get('locale'));
        if ($locale === null) {
            return $target;
        }

        $user = $request->user();
        if ($user instanceof User && $user->locale !== $locale->code) {
            User::query()->whereKey($user->id)->update(['locale' => $locale->code]);
        }

        return $target->withCookie(LocaleCookie::make($locale, (bool) config('session.secure')));
    }
}
