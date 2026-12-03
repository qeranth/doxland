<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\NotificationPrefs;
use App\Core\Data\Profile;
use App\Core\Data\SocialCodes;
use App\Core\Profiles;
use App\Core\Ranks;
use App\Core\SocialApi;
use App\Core\StylesApi;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Support\I18n\LocaleCookie;
use App\Support\I18n\Locales;
use App\Support\Internal\ServiceRefusal;
use App\Support\Metrics;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use App\Support\Refusals;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use App\View\NameStyles;
use Carbon\CarbonImmutable;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Log;
use Illuminate\View\View;

final class ProfileController extends Controller
{
    public function __construct(
        private readonly TwoFactor $twoFactor,
        private readonly Locales $locales,
        private readonly Ranks $ranks,
        private readonly CoreClient $core,
        private readonly Profiles $profiles,
        private readonly SocialApi $social,
        private readonly SessionRegistry $sessions,
        private readonly PayClient $pay,
        private readonly TgClient $telegram,
        private readonly StylesApi $styles,
        private readonly Metrics $metrics,
    ) {}

    public function show(Request $request): View
    {
        $user = CurrentUser::of($request);
        $session = $request->session();
        $actor = Actor::fromRequest($request);
        Ranks::forget($session);
        $rank = $this->guard('rank', fn (): ?string => $this->ranks->accountLimits($session, $actor)->rank, null);
        $themes = Themes::usable($rank);

        return view('account.overview', [
            'user' => $user,
            'blocks' => [
                'pastes' => $this->guard('pastes', fn (): array => $this->pasteCounts($actor), null),
                'profile' => $this->guard('profile', fn (): array => $this->profileBlock($actor, $user), null),
                'notifications' => $this->guard('notifications', fn (): NotificationPrefs => $this->social->prefs($actor), null),
                'security' => $this->guard('security', fn (): array => [
                    'twoFactor' => $this->twoFactor->state($user),
                    'devices' => $this->sessions->countActive($user),
                ], null),
                'telegram' => $this->guard('telegram', fn (): array => ['linked' => $this->telegram->link($actor, $user->id)->linked], null),
                'rank' => $this->guard('rank_block', fn (): array => $this->rankBlock($actor), null),
            ],
            'prefs' => [
                'theme' => Themes::effective($user->theme, $rank),
                'themes' => $themes,
                'shortcuts' => $user->shortcuts,
            ],
            'locales' => $this->locales->all(),
            'themes' => $themes,
            'style' => $this->guard('style', fn (): array => StylesApi::view($rank, $rank === null ? ['colour' => null, 'effect' => 'none'] : $this->styles->stored($actor)), null),
        ]);
    }

    public function style(Request $request): RedirectResponse
    {
        $refused = $this->saveStyle($request);
        if ($refused !== null) {
            return $refused;
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.profile.saved')]);

        return redirect()->route('account.show', [], 303);
    }

    private function saveStyle(Request $request): ?RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $colour = $request->request->get('colour');
        $effect = $request->request->get('effect');
        $colour = $colour === null || $colour === '' || $colour === 'default' ? null : $colour;
        $effect = $effect === null || $effect === '' ? 'none' : $effect;
        $reset = $colour === null && $effect === 'none';
        $rank = $reset ? null : $this->guard('rank', fn (): ?string => $this->ranks->accountLimits($request->session(), $actor)->rank, null);
        if (($colour !== null && ! is_string($colour)) || ! is_string($effect) || (! $reset && ! NameStyles::allowed($rank, $colour, $effect))) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'style', 'result' => 'not_allowed']);

            return redirect()->route('account.show', [], 303)->withErrors(['style' => Text::code('style_not_allowed')]);
        }
        $response = $this->styles->save($actor, $colour, $effect);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'style', 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.show', [], 303)->withErrors(['style' => Refusals::message($response)]);
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => 'style', 'result' => 'saved']);

        return null;
    }

    public function update(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if ($request->request->has('colour') || $request->request->has('effect')) {
            $refused = $this->saveStyle($request);
            if ($refused !== null) {
                return $refused;
            }
        }
        $locale = $this->locales->find(FormInput::choice($request, 'locale', $this->locales->codes()));
        if ($locale === null) {
            return redirect()->route('account.show', [], 303)->withErrors(['locale' => Text::get('account.errors.locale_invalid')]);
        }
        $theme = Themes::parse($request->request->get('theme') ?? $user->theme);
        $shortcuts = $request->request->has('theme') ? Shortcuts::parse($request->request->get('shortcuts') ?? '0') : $user->shortcuts;
        if ($theme === null || $shortcuts === null) {
            return redirect()->route('account.show', [], 303)->withErrors(['theme' => Text::code('invalid')]);
        }
        $rank = $this->guard('rank', fn (): ?string => $this->ranks->accountLimits($request->session(), Actor::fromRequest($request))->rank, null);
        if (! in_array($theme, Themes::usable($rank), true) && $theme !== $user->theme) {
            return redirect()->route('account.show', [], 303)->withErrors(['theme' => Text::get('validation.codes.rank_required')]);
        }
        User::query()->whereKey($user->id)->update(['locale' => $locale->code, 'theme' => $theme, 'shortcuts' => $shortcuts]);
        app()->setLocale($locale->code);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.profile.saved')]);

        return redirect()->route('account.show', [], 303)
            ->withCookie(LocaleCookie::make($locale, (bool) config('session.secure')))
            ->withCookie(Themes::cookie($theme))
            ->withCookie(Shortcuts::cookie($shortcuts));
    }

    /** @return array{pastes: int, saved: int, collections: int} */
    private function pasteCounts(Actor $actor): array
    {
        $response = $this->core->get('/account/summary', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return [
            'pastes' => Json::int($response->json, 'pastes', 0, SocialCodes::MAX_COUNT),
            'saved' => Json::int($response->json, 'saved', 0, SocialCodes::MAX_COUNT),
            'collections' => Json::int($response->json, 'collections', 0, SocialCodes::MAX_COUNT),
        ];
    }

    /** @return array{bio: string, banner: string} */
    private function profileBlock(Actor $actor, User $user): array
    {
        $response = $this->profiles->response($actor, $user->id);
        $profile = Profile::fromArray($response->json);
        $banner = SocialApi::profileExtras($response, $user->id)['banner'];

        return ['bio' => $profile->bioState ?? 'none', 'banner' => $banner->state ?? 'none'];
    }

    /** @return array{rank: string|null, since: CarbonImmutable|null} */
    private function rankBlock(Actor $actor): array
    {
        $account = $this->pay->account($actor);
        $since = null;
        foreach ($account->grants as $grant) {
            if ($grant->revokedAt === null && $grant->rank === $account->displayRank() && ($since === null || $grant->grantedAt->lessThan($since))) {
                $since = $grant->grantedAt;
            }
        }

        return ['rank' => $account->displayRank(), 'since' => $since];
    }

    /**
     * @template T
     *
     * @param  callable(): T  $load
     * @param  T  $fallback
     * @return T
     */
    private function guard(string $block, callable $load, mixed $fallback): mixed
    {
        try {
            return $load();
        } catch (CoreUnavailable|CoreFailure|PayUnavailable|TgUnavailable|ServiceRefusal $exception) {
            Log::warning('account block unavailable', ['event' => 'account_block_unavailable', 'kind' => $block, 'error_kind' => $exception::class]);
            $this->metrics->increment('doxland_web_degraded_total', ['part' => $exception instanceof PayUnavailable ? 'pay' : ($exception instanceof TgUnavailable ? 'tg' : 'core')]);

            return $fallback;
        }
    }
}
