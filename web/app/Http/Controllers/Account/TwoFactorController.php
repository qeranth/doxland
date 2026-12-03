<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Auth\Totp;
use App\Auth\TwoFactor;
use App\Auth\TwoFactorState;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Http\Controllers\Controller;
use BaconQrCode\Renderer\Image\SvgImageBackEnd;
use BaconQrCode\Renderer\ImageRenderer;
use BaconQrCode\Renderer\RendererStyle\RendererStyle;
use BaconQrCode\Writer;
use Carbon\CarbonImmutable;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\View\View;

final class TwoFactorController extends Controller
{
    public const CODES_FLASH = 'doxland.recovery_codes';

    public function __construct(
        private readonly TwoFactor $twoFactor,
        private readonly Authenticator $authenticator,
        private readonly SessionRegistry $sessions,
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
    ) {}

    public function show(Request $request): View
    {
        $user = CurrentUser::of($request);
        $state = $this->twoFactor->state($user);
        $fresh = Authenticator::isReauthFresh($request);
        $secret = $state === TwoFactorState::Pending && $fresh ? $this->twoFactor->pendingSecret($user) : null;
        $codes = $request->session()->get(self::CODES_FLASH);

        $on = $this->twoFactor->isOn($user);
        $island = $on && $this->passkeys->available() && $this->store->hasActive($user->id)
            ? $this->passkeys->requestIsland($request->session(), ['step_up:twofactor_disable', 'step_up:recovery_codes'], $user)
            : null;

        return view('account.two-factor', [
            'user' => $user,
            'state' => $state,
            'twoFactorOn' => $on,
            'reauthFresh' => $fresh,
            'manualKey' => $secret === null ? null : implode(' ', mb_str_split($secret, 4)),
            'recoveryCodes' => is_array($codes) ? array_values(array_filter($codes, is_string(...))) : [],
            'remaining' => $on ? $this->twoFactor->remainingRecoveryCodes($user) : 0,
            'canDisable' => $this->twoFactor->canRemoveTotp($user),
            'stepupOptions' => $island,
            'stepUpOptions' => $island,
        ]);
    }

    public function enable(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if (! $this->twoFactor->begin($user)) {
            return $this->back(['code' => Text::get('account.two_factor.already_on')]);
        }

        return redirect()->route('account.2fa', [], 303);
    }

    public function qr(Request $request): Response
    {
        $user = CurrentUser::of($request);
        $secret = $this->twoFactor->pendingSecret($user);
        if ($secret === null) {
            abort(404);
        }
        $issuer = config('app.name');
        $uri = Totp::provisioningUri(is_string($issuer) && $issuer !== '' ? $issuer : 'doxland', $user->username, $secret);
        $svg = (new Writer(new ImageRenderer(new RendererStyle(240, 2), new SvgImageBackEnd)))->writeString($uri);

        return response($svg, 200, [
            'Content-Type' => 'image/svg+xml',
            'Cache-Control' => 'no-store, private',
            'Content-Security-Policy' => "default-src 'none'; frame-ancestors 'none'; sandbox",
            'X-Content-Type-Options' => 'nosniff',
        ]);
    }

    public function confirm(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $codes = $this->twoFactor->confirm($user, FormInput::string($request, 'code', 32) ?? '', CarbonImmutable::now()->getTimestamp());
        if ($codes === null) {
            return $this->back(['code' => Text::get('account.two_factor.code_invalid')]);
        }
        $this->authenticator->markSecondFactor($request);
        $this->sessions->revokeAll($user->id, CurrentUser::sessionId($request));
        if ($codes !== []) {
            $request->session()->flash(self::CODES_FLASH, $codes);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.two_factor.enabled')]);

        return redirect()->route('account.2fa', [], 303);
    }

    public function disable(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if (! $this->twoFactor->canRemoveTotp($user)) {
            return $this->back(['code' => Text::get('account.two_factor.staff_cannot_disable')]);
        }
        if ($this->twoFactor->state($user) === TwoFactorState::On) {
            $error = $this->authenticator->stepUpError($request, $user, 'twofactor_disable');
            if ($error !== null) {
                return $this->back(['code' => $error]);
            }
        }
        $this->twoFactor->disable($user);
        $request->session()->forget(Authenticator::SECOND_FACTOR_AT);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.two_factor.disabled')]);

        return redirect()->route('account.2fa', [], 303);
    }

    public function recoveryCodes(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if (! $this->twoFactor->isOn($user)) {
            return $this->back(['code' => Text::get('account.two_factor.not_on')]);
        }
        $error = $this->authenticator->stepUpError($request, $user, 'recovery_codes');
        if ($error !== null) {
            return $this->back(['code' => $error]);
        }
        $codes = $this->twoFactor->regenerateRecoveryCodes($user);
        if ($codes === null) {
            return $this->back(['code' => Text::get('account.two_factor.not_on')]);
        }
        $request->session()->flash(self::CODES_FLASH, $codes);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.two_factor.codes_regenerated')]);

        return redirect()->route('account.2fa', [], 303);
    }

    /** @param array<string, string> $errors */
    private function back(array $errors): RedirectResponse
    {
        return redirect()->route('account.2fa', [], 303)->withErrors($errors);
    }
}
