@use('App\View\Keyboard')
@use('App\View\Prefs')
@extends('layouts.site')
@php
    $keyRows = Keyboard::rows();
    $keyForms = Prefs::forms(request());
    $keyShortcuts = Prefs::shortcuts(request(), auth()->user());
    $commands = ['help' => 'help [command]', 'new' => 'new [title…]', 'next' => 'next', 'random' => 'random', 'open' => 'open <id>', 'search' => 'search <words…>', 'browse' => 'browse [newest|trending|best|following]', 'ls' => 'ls', 'cat' => 'cat <id>', 'whoami' => 'whoami', 'inbox' => 'inbox', 'theme' => 'theme [name]', 'lang' => 'lang [code]', 'keys' => 'keys on|off', 'banner' => 'banner <words…>', 'history' => 'history', 'date' => 'date', 'clear' => 'clear', 'exit' => 'exit'];
@endphp

@section('title', __('public.keyboard.title'))

@section('content')
<div class="page">
<h2>{{ __('public.keyboard.title') }}</h2>
<p class="lead">{{ __('public.keyboard.intro') }}</p>
@if ($keyForms)
<form method="post" action="{{ url('/prefs/keys') }}" class="actions" data-keys-form>
@csrf
<input type="hidden" name="return_to" value="/keyboard">
<button type="submit" name="keys" value="{{ $keyShortcuts ? '0' : '1' }}" class="btn" aria-pressed="{{ $keyShortcuts ? 'true' : 'false' }}">[&nbsp;{{ $keyShortcuts ? __('public.keyboard.switch_on') : __('public.keyboard.switch_off') }}&nbsp;]</button>
</form>
@endif
<x-table :caption="__('public.keyboard.title')" class="cards keys-table">
<thead><tr><th scope="col">{{ __('public.keyboard.col_keys') }}</th><th scope="col">{{ __('public.keyboard.col_does') }}</th><th scope="col">{{ __('public.keyboard.col_where') }}</th></tr></thead>
<tbody>
@foreach ($keyRows as $keyRow)
<tr>
<td class="nowrap" data-label="{{ __('public.keyboard.col_keys') }}">{{ Keyboard::html($keyRow['keys']) }}</td>
<td data-label="{{ __('public.keyboard.col_does') }}">{{ __('public.keyboard.'.$keyRow['action']) }}</td>
<td class="scope" data-label="{{ __('public.keyboard.col_where') }}">{{ __('public.keyboard.scopes.'.$keyRow['scope']) }}</td>
</tr>
@endforeach
</tbody>
</x-table>
<h2 id="terminal">{{ __('public.keyboard.terminal_title') }}</h2>
<p>{{ __('public.keyboard.terminal_intro') }} <button type="button" class="linkish" data-terminal-open hidden>[&nbsp;{{ __('public.keyboard.terminal_open') }}&nbsp;]</button></p>
<x-table :caption="__('public.keyboard.terminal_title')" class="cards keys-table">
<thead><tr><th scope="col">{{ __('public.keyboard.col_command') }}</th><th scope="col">{{ __('public.keyboard.col_does') }}</th></tr></thead>
<tbody>
@foreach ($commands as $command => $usage)
<tr>
<td class="nowrap" data-label="{{ __('public.keyboard.col_command') }}"><code dir="ltr">{{ $usage }}</code></td>
<td data-label="{{ __('public.keyboard.col_does') }}">{{ __('public.keyboard.commands.'.$command) }}</td>
</tr>
@endforeach
</tbody>
</x-table>
<noscript><p class="notice notice-info">[*] {{ __('public.keyboard.nojs') }}</p></noscript>
</div>
@endsection
