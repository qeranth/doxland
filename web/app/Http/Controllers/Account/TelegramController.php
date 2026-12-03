<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Core\Actor;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonErrors;
use App\Support\Http\Secrets;
use App\Support\Internal\ServiceRefusal;
use App\Support\Onion;
use App\Support\Qr\QrRender;
use App\Support\SiteUrl;
use App\Telegram\TgClient;
use Carbon\CarbonImmutable;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class TelegramController extends Controller
{
    public const LINK_FLASH = 'telegram_link';

    public const FIELD_PREFIX = 'tg_';

    public const REQUIRED_FIELDS = ['id', 'auth_date', 'hash'];

    public const WIDGET_FIELDS = ['tg_id', 'tg_first_name', 'tg_last_name', 'tg_username', 'tg_photo_url', 'tg_auth_date', 'tg_hash'];

    public function __construct(
        private readonly TgClient $telegram,
        private readonly Throttle $throttle,
    ) {}

    public function show(Request $request): Response
    {
        $user = CurrentUser::of($request);
        $pending = self::pending($request->session()->get(self::LINK_FLASH));
        if ($pending !== null) {
            Secrets::carry($request, 'link_token');
        }

        return response()->view('account.telegram', [
            'link' => $this->telegram->link(Actor::fromRequest($request), $user->id),
            'pending' => $pending,
            'stateUrl' => route('account.telegram.state', absolute: false),
            'widgetUrl' => self::widgetUrl(),
        ]);
    }

    public function link(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if ($this->throttle->attempt(ThrottleRule::TelegramLink, $user->id) > 0) {
            return $this->fail($request, Text::get('validation.codes.rate_limited'));
        }
        try {
            $token = $this->telegram->issueLinkToken(Actor::fromRequest($request));
        } catch (ServiceRefusal $refusal) {
            return $this->fail($request, Text::get('validation.codes.'.($refusal->is('already_linked') ? 'already_linked' : 'rate_limited')));
        }
        $request->session()->flash(self::LINK_FLASH, [
            'deep_link' => $token->deepLink,
            'expires_at' => CarbonImmutable::now()->getTimestamp() + $token->secondsLeft,
        ]);

        return redirect()->route('account.telegram', [], 303);
    }

    public function state(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $blocked = $this->throttle->attempt(ThrottleRule::TelegramState, $user->id);
        if ($blocked > 0) {
            return JsonErrors::code(429, 'rate_limited', $blocked);
        }
        $link = $this->telegram->link(Actor::fromRequest($request), $user->id);

        return response()->json(['linked' => $link->linked], 200, ['Cache-Control' => 'no-store']);
    }

    public function unlink(Request $request): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            return $this->back(['confirm' => Text::get('validation.codes.confirm_required')]);
        }
        $user = CurrentUser::of($request);
        try {
            $this->telegram->unlink(Actor::fromRequest($request), $user->id, null);
        } catch (ServiceRefusal) {
            return $this->back(['confirm' => Text::get('validation.codes.not_linked')]);
        }

        return $this->done($request, Text::get('account.telegram.unlinked'));
    }

    public function visibility(Request $request): RedirectResponse
    {
        $hidden = FormInput::choice($request, 'hidden', ['0', '1']);
        if ($hidden === null) {
            return $this->back(['hidden' => Text::get('validation.codes.invalid', ['field' => Text::get('account.telegram.in_channel')])]);
        }
        $user = CurrentUser::of($request);
        try {
            $link = $this->telegram->setHidden(Actor::fromRequest($request), $user->id, $hidden === '1');
        } catch (ServiceRefusal) {
            return $this->back(['hidden' => Text::get('validation.codes.not_linked')]);
        }

        return $this->done($request, Text::get($link->hidden ? 'account.telegram.hidden_notice' : 'account.telegram.shown_notice'));
    }

    public function widget(): Response
    {
        if (self::widgetUrl() === null) {
            abort(404);
        }

        return response()->view('account.telegram-widget', ['action' => route('account.telegram.widget.store', absolute: false)]);
    }

    public function widgetStore(Request $request): RedirectResponse
    {
        if (self::widgetUrl() === null) {
            abort(404);
        }
        $user = CurrentUser::of($request);
        if ($this->throttle->attempt(ThrottleRule::TelegramWidget, $user->id) > 0) {
            return $this->fail($request, Text::get('validation.codes.rate_limited'));
        }
        $fields = self::widgetFields($request->request->all());
        if ($fields === null) {
            return $this->fail($request, Text::get('validation.codes.widget_invalid'));
        }
        try {
            $this->telegram->widget(Actor::fromRequest($request), $fields);
        } catch (ServiceRefusal $refusal) {
            return $this->fail($request, Text::get('validation.codes.'.($refusal->is('already_linked', 'telegram_taken') ? $refusal->error : 'widget_invalid')));
        }

        return $this->done($request, Text::get('account.telegram.linked_notice'));
    }

    /**
     * @param  array<array-key, mixed>  $input
     * @return array<string, string>|null
     */
    public static function widgetFields(array $input): ?array
    {
        $fields = [];
        foreach ($input as $name => $value) {
            if (! is_string($name) || ! str_starts_with($name, self::FIELD_PREFIX)) {
                continue;
            }
            $key = mb_substr($name, mb_strlen(self::FIELD_PREFIX));
            if (preg_match(TgClient::FIELD_KEY, $key) !== 1 || ! is_string($value) || mb_strlen($value, '8bit') > TgClient::MAX_FIELD_BYTES
                || ! mb_check_encoding($value, 'UTF-8') || preg_match('/[\p{Cc}]/u', $value) === 1 || count($fields) >= TgClient::MAX_FIELDS) {
                return null;
            }
            $fields[$key] = $value;
        }
        foreach (self::REQUIRED_FIELDS as $required) {
            if (($fields[$required] ?? '') === '') {
                return null;
            }
        }
        if (preg_match('/\A[1-9][0-9]{0,15}\z/', $fields['id']) !== 1 || preg_match('/\A[1-9][0-9]{0,11}\z/', $fields['auth_date']) !== 1
            || preg_match('/\A[0-9a-f]{64}\z/', $fields['hash']) !== 1) {
            return null;
        }
        ksort($fields, SORT_STRING);

        return $fields;
    }

    public static function widgetUrl(): ?string
    {
        if (config('doxland.tg.login_widget') !== true || Onion::via(request())) {
            return null;
        }
        $botId = config('doxland.tg.bot_id');
        if (! is_string($botId) && ! is_int($botId)) {
            return null;
        }
        $botId = (string) $botId;
        if (preg_match('/\A[1-9][0-9]{4,11}\z/', $botId) !== 1) {
            return null;
        }
        $origin = SiteUrl::base();

        return 'https://oauth.telegram.org/auth?'.http_build_query([
            'bot_id' => $botId,
            'origin' => $origin,
            'return_to' => $origin.'/account/telegram/widget',
        ], '', '&', PHP_QUERY_RFC3986);
    }

    /** @return array{deepLink: string, secondsLeft: int, qr: QrRender}|null */
    public static function pending(mixed $flash): ?array
    {
        if (! is_array($flash)) {
            return null;
        }
        $link = $flash['deep_link'] ?? null;
        $expires = $flash['expires_at'] ?? null;
        if (! is_string($link) || preg_match('#\Ahttps://t\.me/[A-Za-z0-9_]{5,32}\?start=lk_[A-Za-z0-9_-]{43}\z#', $link) !== 1 || ! is_int($expires)) {
            return null;
        }
        $left = $expires - CarbonImmutable::now()->getTimestamp();
        if ($left <= 0) {
            return null;
        }

        return ['deepLink' => $link, 'secondsLeft' => min($left, 600), 'qr' => QrRender::encode($link)];
    }

    /** @param array<string, string> $errors */
    private function back(array $errors): RedirectResponse
    {
        return redirect()->route('account.telegram', [], 303)->withErrors($errors);
    }

    private function fail(Request $request, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'error', 'text' => $message]);

        return redirect()->route('account.telegram', [], 303);
    }

    private function done(Request $request, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route('account.telegram', [], 303);
    }
}
