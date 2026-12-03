<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Http\Controllers\Controller;
use App\Support\Onion;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class OnionController extends Controller
{
    public function __invoke(Request $request): Response
    {
        $host = Onion::host();
        abort_if($host === null, 404);

        return response()->view('pages.onion', [
            'onionHost' => $host,
            'onionUrl' => 'http://'.$host.'/',
            'viaOnion' => Onion::via($request),
            'clearHost' => Onion::clearHost(),
        ]);
    }
}
