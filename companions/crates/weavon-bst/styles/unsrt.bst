FUNCTION {reset.sequence} { #0 'idx := }
FUNCTION {number.entry} { count.entry serial int.to.str$ 'label := measure }
FUNCTION {print.numbered} { open.item emit }
EXECUTE {reset.sequence}
ITERATE {number.entry}
EXECUTE {open.list}
ITERATE {print.numbered}
EXECUTE {close.list}
