import { Route, Routes } from 'react-router-dom'
import Files from './pages/Files'
import Home from './pages/Home'

function App() {
  return (
    <Routes>
      <Route path="/" element={<Home />} />
      <Route path="/files" element={<Files />} />
    </Routes>
  )
}

export default App
