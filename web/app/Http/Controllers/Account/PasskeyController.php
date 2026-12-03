<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\Passkey;
use App\Auth\WebAuthn\PasskeyFailure;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\Verifier;
use App\Http\Controllers\Controller;
use App\Support\TextField;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PasskeyController extends Controller
{
    public function __construct(
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
        private readonly TwoFactor $twoFactor,
        private readonly Authenticator $authenticator,
    ) {}

    public function index(Request $request): View
    {
        $user = CurrentUser::of($request);
        $session = $request->session();
        $list = $this->store->forUser($user);
        $on = $this->twoFactor->isOn($user);
        $codes = $session->get(TwoFactorController::CODES_FLASH);
        $register = count($list) < Passkey::MAX_PER_USER ? $this->passkeys->creationIsland($session, $user) : null;
        $stepUp = $on && $this->store->hasActive($user->id)
            ? $this->passkeys->requestIsland($session, ['step_up:passkey_register', 'step_up:passkey_delete'], $user)
            : null;

        return view('account.passkeys', [
            'passkeys' => $list,
            'available' => true,
            'max' => Passkey::MAX_PER_USER,
            'atLimit' => count($list) >= Passkey::MAX_PER_USER,
            'twoFactorOn' => $on,
            'needsCode' => $on,
            'reauthFresh' => Authenticator::isReauthFresh($request),
            'passkeyOptions' => $register,
            'registerOptions' => $register,
            'stepupOptions' => $stepUp,
            'stepUpOptions' => $stepUp,
            'recoveryCodes' => is_array($codes) ? array_values(array_filter($codes, is_string(...))) : [],
            'removable' => array_map(fn (Passkey $passkey): bool => $this->twoFactor->canRemovePasskey($user, $passkey->id), $list),
        ]);
    }

    public function store(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $name = TextField::line($request->request->get('name'), 1, Passkey::NAME_MAX);
        $response = FormInput::string($request, 'passkey_response', Verifier::MAX_RESPONSE);
        if (! $name->ok()) {
            return $this->back(['name' => Text::get('account.passkeys.name_invalid', ['max' => Passkey::NAME_MAX])]);
        }
        if ($response === null || $response === '') {
            return $this->back(['passkey' => Text::get('account.passkeys.errors.failed')]);
        }
        if ($this->twoFactor->isOn($user)) {
            $error = $this->authenticator->stepUpError($request, $user, 'passkey_register');
            if ($error !== null) {
                return $this->back(['code' => $error]);
            }
        }
        try {
            $result = $this->passkeys->register($request->session(), $user, $response, (string) $name->value, $request->request->get('passwordless') === '1');
        } catch (PasskeyFailure $failure) {
            return $this->back(['passkey' => self::message($failure)]);
        }
        if ($result['codes'] !== null) {
            $request->session()->flash(TwoFactorController::CODES_FLASH, $result['codes']);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.passkeys.registered')]);

        return redirect()->route('account.passkeys', [], 303);
    }

    public function rename(Request $request, string $uuid): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $name = TextField::line($request->request->get('name'), 1, Passkey::NAME_MAX);
        if (! $name->ok()) {
            return $this->back(['name' => Text::get('account.passkeys.name_invalid', ['max' => Passkey::NAME_MAX])]);
        }
        if (! $this->passkeys->rename($user, $uuid, (string) $name->value)) {
            abort(404);
        }

        return $this->done($request, Text::get('account.passkeys.renamed'));
    }

    public function passwordless(Request $request, string $uuid): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $passkey = $this->store->get($user, $uuid);
        if ($passkey === null) {
            abort(404);
        }
        $enable = $request->request->get('passwordless') === '1';
        if ($enable && (! $passkey->discoverable || $passkey->suspended())) {
            return $this->back(['passkey' => Text::get('account.passkeys.not_discoverable')]);
        }
        if (! $this->store->setPasswordless($user, $uuid, $enable)) {
            return $this->back(['passkey' => Text::get('account.passkeys.errors.failed')]);
        }

        return $this->done($request, Text::get($enable ? 'account.passkeys.passwordless_on' : 'account.passkeys.passwordless_off'));
    }

    public function destroy(Request $request, string $uuid): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $passkey = $this->store->get($user, $uuid);
        if ($passkey === null) {
            abort(404);
        }
        if (! FormInput::confirmed($request)) {
            return $this->back(['passkey' => Text::get('account.passkeys.confirm_required')]);
        }
        if (! $this->twoFactor->canRemovePasskey($user, $uuid)) {
            return $this->back(['passkey' => Text::get('account.passkeys.staff_last_factor')]);
        }
        if ($this->twoFactor->isOn($user)) {
            $error = $this->authenticator->stepUpError($request, $user, 'passkey_delete');
            if ($error !== null) {
                return $this->back(['code' => $error]);
            }
        }
        if (! $this->passkeys->delete($user, $uuid)) {
            abort(404);
        }

        return $this->done($request, Text::get('account.passkeys.deleted'));
    }

    public static function message(PasskeyFailure $failure): string
    {
        return match ($failure->reason) {
            'passkey_limit' => Text::get('validation.codes.passkey_limit', ['max' => Passkey::MAX_PER_USER]),
            'passkey_not_discoverable' => Text::get('validation.codes.passkey_not_discoverable'),
            'throttled' => Text::get('account.passkeys.throttled'),
            'counter_regression', 'suspended' => Text::get('validation.codes.passkey_suspended'),
            default => Text::get('account.passkeys.errors.failed'),
        };
    }

    private function done(Request $request, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route('account.passkeys', [], 303);
    }

    /** @param array<string, string> $errors */
    private function back(array $errors): RedirectResponse
    {
        return redirect()->route('account.passkeys', [], 303)->withErrors($errors);
    }
}
