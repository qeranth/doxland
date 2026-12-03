@props(['title', 'id', 'available' => true])
<section {{ $attributes->class(['acct-block']) }} aria-labelledby="{{ $id }}">
<h3 id="{{ $id }}">{{ $title }}</h3>
@if ($available)
{{ $slot }}
@else
<p class="acct-line"><span class="meta">{{ __('account.common.unavailable') }}</span> <a href="{{ url()->current() }}">[&nbsp;{{ __('account.common.try_again') }}&nbsp;]</a></p>
@endif
</section>
