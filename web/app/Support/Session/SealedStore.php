<?php

declare(strict_types=1);

namespace App\Support\Session;

use App\Seal\EpochSeals;
use App\Seal\Purpose;
use Closure;
use Illuminate\Session\Store;
use SessionHandlerInterface;

final class SealedStore extends Store
{
    /** @param Closure(): EpochSeals $seals */
    public function __construct(string $name, SessionHandlerInterface $handler, private readonly Closure $seals, string $serialization)
    {
        parent::__construct($name, $handler, null, $serialization);
    }

    /** @param string $data */
    protected function prepareForUnserialize($data): string
    {
        $opened = ($this->seals)()->open(Purpose::Session, $this->getId(), $data);

        return $opened ?? ($this->serialization === 'json' ? '[]' : serialize([]));
    }

    /** @param string $data */
    protected function prepareForStorage($data): string
    {
        return ($this->seals)()->seal(Purpose::Session, $this->getId(), $data);
    }
}
