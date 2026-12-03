<?php

declare(strict_types=1);

namespace App\Auth\Middleware;

use App\Auth\Authenticator;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Models\User;
use Carbon\CarbonImmutable;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final readonly class EnsureSessionIsValid
{
    public const ATTRIBUTE = 'doxland.session_id';

    public function __construct(
        private SessionRegistry $sessions,
        private Authenticator $authenticator,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $user = $request->user();
        if (! $user instanceof User) {
            return $next($request);
        }
        $now = CarbonImmutable::now();
        $session = $this->sessions->current($request, $user);
        if ($session === null || $this->sessions->isExpired($session, $now) || $user->isBanned()) {
            if ($session !== null) {
                $this->sessions->revoke($user, $session->id);
            }
            $this->authenticator->logout($request);
            $request->session()->flash('notice', ['type' => 'info', 'text' => Text::get('account.notice.session_ended')]);

            return redirect()->route('login', [], 303);
        }
        if ($this->sessions->needsTouch($session, $now)) {
            $this->sessions->touch($session);
        }
        $request->attributes->set(self::ATTRIBUTE, $session->id);

        return $next($request);
    }
}
