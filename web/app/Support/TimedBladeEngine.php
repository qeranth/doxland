<?php

declare(strict_types=1);

namespace App\Support;

use Illuminate\Contracts\Foundation\Application;
use Illuminate\Filesystem\Filesystem;
use Illuminate\View\Compilers\CompilerInterface;
use Illuminate\View\Engines\CompilerEngine;

final class TimedBladeEngine extends CompilerEngine
{
    public function __construct(CompilerInterface $compiler, Filesystem $files, private readonly Application $app)
    {
        parent::__construct($compiler, $files);
    }

    /** @param array<string, mixed> $data */
    public function get($path, array $data = []): string
    {
        return $this->app->make(Phases::class)->measure('view', fn (): string => parent::get($path, $data));
    }
}
