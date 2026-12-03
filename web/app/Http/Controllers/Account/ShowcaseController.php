<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Banner;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Profile;
use App\Core\Profiles;
use App\Core\Ranks;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Support\FormClaim;
use App\Support\FormTokens;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class ShowcaseController extends Controller
{
    public const BIO_MAX_CHARS = 500;

    public const PIN_SLOTS = 5;

    public const CANDIDATES = 50;

    private const PIN_CODES = ['not_pinnable', 'duplicate', 'too_many', 'rank_required'];

    public function __construct(
        private readonly Profiles $profiles,
        private readonly Ranks $ranks,
        private readonly CoreClient $core,
        private readonly FormTokens $tokens,
        private readonly Throttle $throttle,
        private readonly SocialApi $social,
    ) {}

    public function show(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $user = CurrentUser::of($request);
        $response = $this->profiles->response($actor, $user->id);
        $profile = Profile::fromArray($response->json);
        $state = $profile->bioState ?? 'none';
        $rank = $this->ranks->accountLimits($request->session(), $actor)->rank;

        return response()->view('account.showcase', [
            'rank' => $rank,
            'bio' => $state === 'none' ? null : ['text' => $profile->bio['text'] ?? '', 'state' => $state],
            'bioToken' => $this->tokens->issue('bio'),
            'pins' => $profile->pins,
            'candidates' => $this->candidates($actor, $user->id),
            'banner' => SocialApi::profileExtras($response, $user->id)['banner'],
            'canBanner' => $rank === 'rich' || $rank === 'elite',
            'bannerToken' => $this->tokens->issue('banner'),
        ]);
    }

    public function bio(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $session = $request->session();
        $token = $request->request->get(FormTokens::FIELD);
        if (! is_string($token) || $this->tokens->check('bio', $token) === null) {
            return $this->back($request, ['form_token' => Text::get('validation.codes.form_expired')], true);
        }
        $raw = $request->request->get('content');
        $content = is_string($raw) ? trim(str_replace("\r\n", "\n", $raw)) : '';
        $error = match (true) {
            $content === '' => 'required',
            mb_strlen($content, '8bit') > self::BIO_MAX_CHARS * 4 || ! mb_check_encoding($content, 'UTF-8') => 'invalid',
            mb_strlen($content) > self::BIO_MAX_CHARS => 'too_long',
            str_contains($content, "\0") => 'contains_nul',
            preg_match('/[\x{0001}-\x{0009}\x{000B}-\x{001F}\x{007F}\x{202A}-\x{202E}\x{2066}-\x{2069}\x{FEFF}]/u', $content) === 1 => 'invalid',
            default => null,
        };
        if ($error !== null) {
            return $this->back($request, ['content' => Text::get('validation.codes.'.$error, ['field' => Text::get('account.showcase.bio')])], true);
        }
        if ($this->throttle->attempt(ThrottleRule::ShowcaseBio, $user->id) > 0) {
            return $this->back($request, ['content' => Text::get('validation.codes.rate_limited')], true);
        }
        $claim = $this->tokens->claim('bio', $token);
        if ($claim->status === FormClaim::DONE) {
            return $this->done($request, Text::get('account.showcase.bio_saved'));
        }
        if ($claim->status !== FormClaim::ACQUIRED) {
            return $this->back($request, ['form_token' => Text::get('validation.codes.'.($claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired'))], true);
        }
        try {
            $response = $this->profiles->setBio(Actor::fromRequest($request), $content);
        } catch (CoreUnavailable $unavailable) {
            $this->tokens->release($claim, true);

            throw $unavailable;
        }
        if ($response->status === 200) {
            $this->tokens->complete($claim, Json::string($response->json, 'paste_id', Json::PASTE_ID));

            return $this->done($request, Text::get('account.showcase.bio_saved'));
        }
        $this->tokens->release($claim, $response->status !== 409);
        $code = match (true) {
            $response->status === 403 => 'rank_required',
            $response->status === 409 && $response->errorCode() === 'no_change' => 'no_change',
            $response->status === 429 => 'rate_limited',
            $response->status === 422 => self::fieldCode($response->fieldErrors()['content'] ?? [], ['too_long', 'invalid', 'contains_nul', 'required']),
            default => throw CoreFailure::from($response),
        };

        return $this->back($request, ['content' => Text::get('validation.codes.'.$code, ['field' => Text::get('account.showcase.bio')])], true);
    }

    public function banner(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $session = $request->session();
        $token = $request->request->get(FormTokens::FIELD);
        if (! is_string($token) || $this->tokens->check('banner', $token) === null) {
            return $this->bannerBack(['content' => Text::get('validation.codes.form_expired')], null);
        }
        $raw = $request->request->get('content');
        $content = is_string($raw) && mb_strlen($raw, '8bit') <= Banner::MAX_BYTES * 2 ? Banner::normalise($raw) : '';
        $error = $content === '' ? 'required' : Banner::problem($content);
        if ($error !== null) {
            $this->tokens->discard('banner', $token);

            return $this->bannerBack(['content' => Text::get('validation.codes.'.$error, ['field' => Text::get('account.showcase.banner')])], is_string($raw) ? $raw : null);
        }
        if ($this->throttle->attempt(ThrottleRule::ShowcaseBanner, $user->id) > 0) {
            return $this->bannerBack(['content' => Text::get('validation.codes.rate_limited')], $content);
        }
        $claim = $this->tokens->claim('banner', $token);
        if ($claim->status === FormClaim::DONE) {
            return $this->done($request, Text::get('account.showcase.banner_saved'));
        }
        if ($claim->status !== FormClaim::ACQUIRED) {
            return $this->bannerBack(['content' => Text::get('validation.codes.'.($claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired'))], $content);
        }
        try {
            $response = $this->social->setBanner(Actor::fromRequest($request), $user->id, $content);
        } catch (CoreUnavailable $unavailable) {
            $this->tokens->release($claim, true);

            throw $unavailable;
        }
        if ($response->status === 200) {
            Json::enum($response->json, 'state', Banner::STATES);
            $this->tokens->complete($claim, $user->id);

            return $this->done($request, Text::get('account.showcase.banner_saved'));
        }
        $this->tokens->release($claim, $response->status !== 409);
        $code = match (true) {
            $response->status === 403 => 'rank_required',
            $response->status === 409 && $response->errorCode() === 'no_change' => 'no_change',
            $response->status === 429 => 'rate_limited',
            $response->status === 422 => self::fieldCode($response->fieldErrors()['content'] ?? [], ['too_long', 'invalid', 'too_wide', 'too_many_lines', 'required']),
            default => throw CoreFailure::from($response),
        };

        return $this->bannerBack(['content' => Text::get('validation.codes.'.$code, ['field' => Text::get('account.showcase.banner')])], $content);
    }

    public function deleteBanner(Request $request): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            $request->session()->flash('notice', ['type' => 'error', 'text' => Text::get('validation.codes.confirm_required')]);

            return redirect()->route('account.showcase', [], 303);
        }
        $response = $this->social->deleteBanner(Actor::fromRequest($request), CurrentUser::of($request)->id);
        if ($response->status === 204 || $response->status === 404) {
            return $this->done($request, Text::get('account.showcase.banner_removed'));
        }

        throw CoreFailure::from($response);
    }

    /** @param array<string, string> $errors */
    private function bannerBack(array $errors, ?string $draft): RedirectResponse
    {
        $redirect = redirect()->route('account.showcase', [], 303)->withErrors($errors, 'banner');
        if ($draft !== null && mb_strlen($draft, '8bit') <= Banner::MAX_BYTES * 2) {
            $redirect->withInput(['content' => $draft]);
        }

        return $redirect;
    }

    public function deleteBio(Request $request): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            $request->session()->flash('notice', ['type' => 'error', 'text' => Text::get('validation.codes.confirm_required')]);

            return redirect()->route('account.showcase', [], 303);
        }
        $response = $this->profiles->deleteBio(Actor::fromRequest($request));
        if ($response->status === 204 || $response->status === 404) {
            return $this->done($request, Text::get('account.showcase.bio_deleted'));
        }

        throw CoreFailure::from($response);
    }

    public function pins(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $actor = Actor::fromRequest($request);
        $chosen = [];
        $errors = [];
        for ($slot = 1; $slot <= self::PIN_SLOTS; $slot++) {
            $value = $request->request->get('pin_'.$slot);
            if ($value === null || $value === '') {
                continue;
            }
            if (! is_string($value) || preg_match(Json::PASTE_ID, $value) !== 1) {
                $errors['pin_'.$slot] = Text::get('validation.codes.not_pinnable');

                continue;
            }
            if (in_array($value, $chosen, true)) {
                $errors['pin_'.$slot] = Text::get('validation.codes.duplicate');

                continue;
            }
            $chosen[$slot] = $value;
        }
        if ($errors !== []) {
            return $this->back($request, $errors);
        }
        if ($this->throttle->attempt(ThrottleRule::ShowcasePins, $user->id) > 0) {
            return $this->back($request, ['pins' => Text::get('validation.codes.rate_limited')]);
        }
        $offered = array_map(
            static fn (PasteMeta $paste): string => $paste->id,
            [...$this->profiles->profile($actor, $user->id)->pins, ...$this->candidates($actor, $user->id)],
        );
        foreach ($chosen as $slot => $id) {
            if (! in_array($id, $offered, true)) {
                $errors['pin_'.$slot] = Text::get('validation.codes.not_pinnable');
            }
        }
        if ($errors !== []) {
            return $this->back($request, $errors);
        }
        $response = $this->profiles->setPins($actor, array_values($chosen));
        if ($response->status === 200) {
            Profiles::pins($response);

            return $this->done($request, Text::get('account.showcase.pins_saved'));
        }
        $code = match (true) {
            $response->status === 403 => 'rank_required',
            $response->status === 429 => 'rate_limited',
            $response->status === 422 => self::fieldCode($response->fieldErrors()['paste_ids'] ?? [], self::PIN_CODES),
            default => throw CoreFailure::from($response),
        };

        return $this->back($request, ['pins' => Text::get('validation.codes.'.$code)]);
    }

    /** @return list<PasteMeta> */
    private function candidates(Actor $actor, string $userId): array
    {
        $response = $this->core->get('/users/'.$userId.'/pastes', ['limit' => self::CANDIDATES], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return array_values(array_filter(
            Page::fromArray($response->json, PasteMeta::listFrom(...))->items,
            static fn (PasteMeta $paste): bool => $paste->ownerId === $userId && $paste->purpose === null && $paste->status === 'active'
                && $paste->visibility === 'public' && ! $paste->hasPassword && ! $paste->burnAfterRead && $paste->maxViews === null,
        ));
    }

    /**
     * @param  list<string>  $codes
     * @param  list<string>  $known
     */
    private static function fieldCode(array $codes, array $known): string
    {
        foreach ($codes as $code) {
            if (in_array($code, $known, true)) {
                return $code;
            }
        }

        return 'invalid';
    }

    /** @param array<string, string> $errors */
    private function back(Request $request, array $errors, bool $keepDraft = false): RedirectResponse
    {
        $redirect = redirect()->route('account.showcase', [], 303)->withErrors($errors);
        if ($keepDraft) {
            $draft = $request->request->get('content');
            if (is_string($draft) && mb_strlen($draft, '8bit') <= self::BIO_MAX_CHARS * 4) {
                $redirect->withInput(['content' => $draft]);
            }
        }

        return $redirect;
    }

    private function done(Request $request, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route('account.showcase', [], 303);
    }
}
