@use('App\View\Format')
@use('App\View\Reactions')
@props(['target', 'url', 'counts' => [], 'mine' => [], 'can' => false, 'premium' => false, 'signIn' => false, 'back' => null])
@php
    $reactCounts = Reactions::counts(is_array($counts) ? $counts : []);
    $reactMine = Reactions::mine(is_array($mine) ? $mine : []);
    $reactCan = $can === true;
@endphp
@if ($reactCounts !== [] || $reactCan || $signIn === true)
<div class="reactions" role="group" aria-label="{{ __('public.reactions.label') }}" data-reactions data-react-url="{{ $url }}" data-target="{{ $target }}" data-can="{{ $reactCan ? '1' : '0' }}">
@foreach ($reactCounts as $reactCode => $reactCount)
@if ($reactCan)
<x-reaction-button :code="$reactCode" :count="$reactCount" :pressed="in_array($reactCode, $reactMine, true)" :url="$url" />
@else
<span class="chip" title="{{ Reactions::label($reactCode, $reactCount) }}"><span aria-hidden="true"><bdi>{{ Reactions::GLYPHS[$reactCode] }}</bdi> {{ Format::number($reactCount) }}</span><span class="sr-only">{{ Reactions::label($reactCode, $reactCount) }}</span></span>
@endif
@endforeach
@if ($reactCan)
<details class="picker">
<summary aria-haspopup="true">[&nbsp;+&nbsp;]<span class="sr-only"> {{ __('public.reactions.add') }}</span></summary>
<div class="picker-list" role="group" aria-label="{{ __('public.reactions.add') }}">
@foreach (Reactions::available($premium === true) as $reactCode)
<x-reaction-button :code="$reactCode" :count="$reactCounts[$reactCode] ?? 0" :pressed="in_array($reactCode, $reactMine, true)" :url="$url" />
@endforeach
@unless ($premium === true)
<p class="hint">{{ __('public.reactions.premium') }}</p>
@endunless
</div>
</details>
@elseif ($signIn === true)
<a href="{{ is_string($back) ? route('login.back', ['path' => $back]) : url('/login') }}">[&nbsp;{{ __('public.reactions.sign_in') }}&nbsp;]</a>
@endif
</div>
@endif
