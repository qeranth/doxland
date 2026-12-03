<?php

declare(strict_types=1);

namespace App\Http\ViewData;

use App\Auth\Authenticator;
use App\Models\User;
use App\Support\Metrics;
use Illuminate\Http\Request;
use Illuminate\View\View;
use Throwable;

final readonly class KeyringComposer
{
    public function __construct(
        private Request $request,
        private Metrics $metrics,
    ) {}

    public function compose(View $view): void
    {
        if (! array_key_exists('keyring', $view->getData())) {
            $view->with('keyring', $this->keyring());
        }
    }

    /** @return array{user: string}|null */
    private function keyring(): ?array
    {
        try {
            $user = $this->request->hasSession() ? $this->request->user() : null;
        } catch (Throwable $exception) {
            $this->metrics->degraded('view', 'keyring_island', $exception);

            return null;
        }

        return $user instanceof User && Authenticator::keyringMarker($this->request) !== null ? ['user' => $user->id] : null;
    }
}
