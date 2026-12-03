<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Http\Controllers\Controller;
use App\Support\Integrity\Subresources;
use App\Support\Onion;
use Illuminate\Http\Response;

final class VerifyController extends Controller
{
    public function __construct(private readonly Subresources $subresources) {}

    public function __invoke(): Response
    {
        $manifest = $this->subresources->manifest();

        return response()->view('pages.verify', [
            'manifest' => $manifest,
            'assets' => $manifest === null ? [] : $manifest->assets,
            'digestValid' => $manifest !== null && $manifest->digestValid,
            'onionHost' => Onion::host(),
        ]);
    }
}
