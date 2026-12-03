<?php

declare(strict_types=1);

namespace App\Auth\Middleware;

use App\Auth\Authenticator;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Models\User;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final readonly class RequireTwoFactor
{
    public function __construct(
        private TwoFactor $twoFactor,
        private Authenticator $authenticator,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $user = $request->user();
        if (! $user instanceof User) {
            abort(404);
        }
        if (! $this->twoFactor->isOn($user)) {
            $request->session()->flash('notice', ['type' => 'error', 'text' => Text::get('account.notice.staff_needs_2fa')]);

            return redirect()->route('account.2fa', [], 303);
        }
        if (! Authenticator::hasSecondFactor($request)) {
            $this->authenticator->logout($request);
            $request->session()->flash('notice', ['type' => 'info', 'text' => Text::get('account.notice.sign_in_with_code')]);

            return redirect()->route('login', [], 303);
        }

        return $next($request);
    }
}
