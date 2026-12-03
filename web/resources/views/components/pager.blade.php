@props(['next' => null, 'first' => null])
@if ($next !== null || $first !== null)
<nav class="pager" aria-label="{{ __('common.pager.label') }}">
@if ($first !== null)
<a href="{{ $first }}">[&nbsp;{{ __('common.lists.first') }}&nbsp;]</a>
@endif
@if ($next !== null)
<a href="{{ $next }}" rel="next">[&nbsp;{{ __('common.lists.next') }}&nbsp;]</a>
@endif
</nav>
@endif
