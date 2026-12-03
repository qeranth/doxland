<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Http\Controllers\Controller;
use App\View\Keyboard;
use Illuminate\Http\Response;

final class ToolsController extends Controller
{
    public function banner(): Response
    {
        return response()->view('tools.banner');
    }

    public function keyboard(): Response
    {
        return response()->view('keyboard', ['keys' => Keyboard::rows()]);
    }
}
