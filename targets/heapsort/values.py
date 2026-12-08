LIMIT = 32
LOW, HIGH = -(2**63), 2**63 - 1


def pack(xs):
    return {'list': [{'int': str(x)} for x in xs]}


def unpack(value):
    if not isinstance(value, dict) or value.keys() != {'list'} or not isinstance(value['list'], list):
        raise ValueError('type')
    xs = []
    for elem in value['list']:
        if not isinstance(elem, dict) or elem.keys() != {'int'} or not isinstance(elem['int'], str):
            raise ValueError('type')
        x = int(elem['int'])
        if str(x) != elem['int']:
            raise ValueError('type')
        xs.append(x)
    return xs


def in_budget(xs):
    return len(xs) <= LIMIT and all(LOW <= x <= HIGH for x in xs)
