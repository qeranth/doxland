<?php

use Illuminate\Support\Facades\Route;

Route::get('/p/{id}', [PasteController::class, 'show'])
    ->where('id', '[0-9A-Za-z]{12}')
    ->name('paste.show');

Route::post('/search', [SearchController::class, 'submit'])
    ->middleware('throttle:search')
    ->name('search.submit');
