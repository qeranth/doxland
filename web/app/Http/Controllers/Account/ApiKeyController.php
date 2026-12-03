<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Core\Actor;
use App\Core\Admin\AccountApi;
use App\Core\CoreFailure;
use App\Core\Data\Json;
use App\Http\Controllers\Controller;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class ApiKeyController extends Controller
{
    public const KEY_FLASH = 'doxland.api_key';

    public function __construct(
        private readonly AccountApi $account,
        private readonly TwoFactor $twoFactor,
        private readonly Authenticator $authenticator,
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
    ) {}

    public function index(Request $request): View
    {
        $key = $request->session()->get(self::KEY_FLASH);
        $user = CurrentUser::of($request);
        $needsCode = $this->twoFactor->isOn($user);
        $island = $needsCode && $this->passkeys->available() && $this->store->hasActive($user->id)
            ? $this->passkeys->requestIsland($request->session(), ['step_up:api_key'], $user)
            : null;

        return view('account.api-keys', [
            'keys' => $this->account->apiKeys(Actor::fromRequest($request)),
            'newKey' => is_string($key) && preg_match('/\Adoxland_[0-9A-Za-z]{32}\z/', $key) === 1 ? $key : null,
            'needsCode' => $needsCode,
            'stepupOptions' => $island,
            'stepUpOptions' => $island,
        ]);
    }

    public function store(Request $request): RedirectResponse
    {
        $name = FormInput::line($request, 'name', 1, 64);
        if ($name === null) {
            return $this->back(['name' => Text::get('account.api_keys.name_invalid')]);
        }
        $user = CurrentUser::of($request);
        if ($this->twoFactor->isOn($user)) {
            $error = $this->authenticator->stepUpError($request, $user, 'api_key');
            if ($error !== null) {
                return $this->back(['code' => $error]);
            }
        }
        $response = $this->account->createApiKey(Actor::fromRequest($request), $name);
        if ($response->status === 201) {
            $request->session()->flash(self::KEY_FLASH, Json::string($response->json, 'key', '/\Adoxland_[0-9A-Za-z]{32}\z/'));

            return redirect()->route('account.api_keys', [], 303);
        }

        return match ($response->status) {
            409 => $this->back(['name' => Text::get('account.api_keys.limit_reached')]),
            422 => $this->back(['name' => Text::get('account.api_keys.name_invalid')]),
            429 => $this->back(['name' => Text::get('account.api_keys.throttled', ['minutes' => (int) ceil(($response->retryAfter() ?? 60) / 60)])]),
            default => throw CoreFailure::from($response),
        };
    }

    public function revoke(Request $request, string $uuid): RedirectResponse
    {
        $response = $this->account->revokeApiKey(Actor::fromRequest($request), $uuid);
        if ($response->status === 204) {
            $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.api_keys.revoked')]);

            return redirect()->route('account.api_keys', [], 303);
        }
        if ($response->status === 404) {
            return $this->back(['key' => Text::get('account.api_keys.not_found')]);
        }

        throw CoreFailure::from($response);
    }

    /** @param array<string, string> $errors */
    private function back(array $errors): RedirectResponse
    {
        return redirect()->route('account.api_keys', [], 303)->withErrors($errors);
    }
}
