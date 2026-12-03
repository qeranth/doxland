<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\SessionRegistry;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Http\Controllers\Controller;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class SecurityController extends Controller
{
    public function __construct(
        private readonly TwoFactor $twoFactor,
        private readonly SessionRegistry $sessions,
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
    ) {}

    public function show(Request $request): Response
    {
        $user = CurrentUser::of($request);

        return response()->view('account.security', [
            'security' => [
                'passwordChangedAt' => $user->usesAccountKeys() ? $user->password_changed_at : null,
                'twoFactor' => $this->twoFactor->state($user),
                'passkeys' => $this->passkeys->available() ? $this->store->count($user) : null,
                'devices' => $this->sessions->countActive($user),
            ],
        ]);
    }
}
