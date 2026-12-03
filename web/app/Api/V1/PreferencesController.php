<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\ApiError;
use App\Api\Body;
use App\Api\Respond;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Ranks;
use App\Models\User;
use App\Support\CodePrefs;
use App\Support\I18n\LocaleCookie;
use App\Support\I18n\Locales;
use App\Support\Metrics;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

final readonly class PreferencesController
{
    public const FIELDS = ['locale', 'theme', 'code_wrap', 'code_numbers', 'shortcuts'];

    public function __construct(
        private Locales $locales,
        private Ranks $ranks,
        private Metrics $metrics,
    ) {}

    public function show(Request $request): JsonResponse
    {
        $user = $request->user();

        return Respond::json($this->current($request, $user instanceof User ? $user : null, $this->rank($request)));
    }

    public function update(Request $request): JsonResponse
    {
        $body = Body::object($request, self::FIELDS);
        if ($body === []) {
            throw ApiError::field('body', 'required');
        }
        $user = $request->user();
        $member = $user instanceof User ? $user : null;
        $rank = $this->rank($request);
        $cookies = [];
        $changes = [];
        $errors = [];
        if (array_key_exists('locale', $body)) {
            $locale = $this->locales->find($body['locale']);
            if ($locale === null) {
                $errors['locale'] = ['invalid'];
            } else {
                $changes['locale'] = $locale->code;
                $cookies[] = LocaleCookie::make($locale, (bool) config('session.secure'));
            }
        }
        if (array_key_exists('theme', $body)) {
            $theme = Themes::parse($body['theme']);
            if ($theme === null) {
                $errors['theme'] = ['invalid'];
            } elseif (! in_array($theme, Themes::usable($rank), true)) {
                $errors['theme'] = ['rank_required'];
            } else {
                $changes['theme'] = $theme;
                $cookies[] = Themes::cookie($theme);
            }
        }
        $wrap = Body::bool($body, 'code_wrap');
        $numbers = Body::bool($body, 'code_numbers');
        if ($wrap !== null || $numbers !== null) {
            $code = CodePrefs::fromRequest($request);
            $cookies[] = (new CodePrefs($wrap ?? $code->wrap, $numbers ?? $code->numbers))->cookie();
        }
        $shortcuts = Body::bool($body, 'shortcuts');
        if ($shortcuts !== null) {
            $changes['shortcuts'] = $shortcuts;
            $cookies[] = Shortcuts::cookie($shortcuts);
        }
        if ($errors !== []) {
            throw ApiError::invalid($errors);
        }
        if ($member !== null && $changes !== []) {
            User::query()->whereKey($member->id)->update($changes);
            $member->forceFill($changes);
        }
        $this->metrics->increment('doxland_web_prefs_total', ['kind' => 'api']);
        $answer = $this->current($request, $member, $rank, $changes, $wrap, $numbers);
        $response = Respond::json($answer);
        foreach ($cookies as $cookie) {
            $response->headers->setCookie($cookie);
        }

        return $response;
    }

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  array<string, mixed>  $changes
     * @return array{preferences: array{locale: string, theme: string, themes: list<string>, code_wrap: bool, code_numbers: bool, shortcuts: bool}}
     */
    private function current(Request $request, ?User $user, ?string $rank, array $changes = [], ?bool $wrap = null, ?bool $numbers = null): array
    {
        $code = CodePrefs::fromRequest($request);
        $locale = $changes['locale'] ?? app()->getLocale();
        $theme = $changes['theme'] ?? ($user !== null ? $user->theme : Themes::guestTheme($request));
        $shortcuts = $changes['shortcuts'] ?? ($user !== null ? $user->shortcuts : Shortcuts::fromCookie($request));

        return ['preferences' => [
            'locale' => is_string($locale) ? $locale : config()->string('doxland.fallback_locale'),
            'theme' => Themes::effective($theme, $rank),
            'themes' => Themes::usable($rank),
            'code_wrap' => $wrap ?? $code->wrap,
            'code_numbers' => $numbers ?? $code->numbers,
            'shortcuts' => $shortcuts === true,
        ]];
    }

    /** @return 'rich'|'elite'|null */
    private function rank(Request $request): ?string
    {
        if (! $request->user() instanceof User) {
            return null;
        }
        try {
            return $this->ranks->accountLimits($request->session(), Actor::fromRequest($request))->rank;
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }
}
