<?php

declare(strict_types=1);

namespace App\Support\Session;

use App\Seal\EpochSeals;
use Illuminate\Session\ArraySessionHandler;
use Illuminate\Session\SessionManager;
use Illuminate\Session\Store;
use SessionHandlerInterface;

final class SealedSessionManager extends SessionManager
{
    private ?Store $ephemeral = null;

    /** @param SessionHandlerInterface $handler */
    protected function buildSession($handler): SealedStore
    {
        return new SealedStore(
            $this->config->string('session.cookie'),
            $handler,
            fn (): EpochSeals => $this->container->make(EpochSeals::class),
            $this->config->string('session.serialization', 'json'),
        );
    }

    /** @param string|null $driver */
    public function driver($driver = null): mixed
    {
        if ($driver === null && $this->ephemeral !== null) {
            return $this->ephemeral;
        }

        return parent::driver($driver);
    }

    public function startEphemeral(): Store
    {
        $this->container->make('session.store');
        $this->ephemeral = new Store(
            $this->config->string('session.cookie'),
            new ArraySessionHandler(max(1, $this->config->integer('session.lifetime', 120))),
            bin2hex(random_bytes(20)),
            $this->config->string('session.serialization', 'json'),
        );

        return $this->ephemeral;
    }

    public function endEphemeral(): void
    {
        $this->ephemeral = null;
    }
}
