" Makes the Weavon commands when Vim loads the plugin. Call weavon#setup() to
" change the options and to lint on save.
if exists('g:loaded_weavon_vim')
  finish
endif
let g:loaded_weavon_vim = 1

if !has('job') || !has('channel') || v:version < 802
  echohl WarningMsg
  echomsg 'Weavon: vim-weavon needs Vim 8.2 with +job and +channel.'
  echohl None
  finish
endif

if &encoding !=# 'utf-8'
  echohl WarningMsg
  echomsg 'Weavon: vim-weavon needs set encoding=utf-8 in your vimrc.'
  echohl None
  finish
endif

let g:weavon_cmd = get(g:, 'weavon_cmd', 'weavon')
let g:weavon_lint_on_save = get(g:, 'weavon_lint_on_save', 1)
let g:weavon_pdf_args = get(g:, 'weavon_pdf_args', [])

call weavon#create_commands()
call weavon#create_autocmd()
