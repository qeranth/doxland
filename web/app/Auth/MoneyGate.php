<?php

declare(strict_types=1);

namespace App\Auth;

use Illuminate\Http\Request;

final readonly class MoneyGate
{
    public const STEP_UP_FORM = 'admin_money';

    public function __construct(
        private Throttle $throttle,
        private Authenticator $authenticator,
    ) {}

    /** @return array<string, string>|null */
    public function refuse(Request $request): ?array
    {
        $admin = CurrentUser::of($request);
        $blocked = $this->throttle->attempt(ThrottleRule::AdminMoney, $admin->id);
        if ($blocked > 0) {
            return ['action' => Text::get('admin.errors.money_throttled', ['minutes' => (int) ceil($blocked / 60)])];
        }
        $error = $this->authenticator->stepUpError($request, $admin, self::STEP_UP_FORM);

        return $error === null ? null : ['code' => $error];
    }
}
